// One Cloudflare token (issue #908): PUT /api/v1/update/token stores the owner's token as
// CLOUDFLARE_TOKEN, then revokes the narrow tokens `blog` minted before (UPDATE_TOKEN,
// STATS_READ_TOKEN) by id, never by name, and keeps any it could not revoke for the next save.
// Real Worker over HTTP against tools/worker-test/fake-update.mjs; the stats marker cases run the
// module in-process, since a real R2 cannot be made to fail one read.

import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, beforeEach, test } from "node:test";

import * as gen from "../../web/admin/src/api/model.gen.ts";
import { hasStatsToken } from "../../crates/worker/js/cf-secrets.mjs";
import { token as tokenCall } from "../../crates/worker/js/update-token.mjs";
import { checkShape } from "../shape-check.mjs";
import { makeKey, startFake } from "./fake-update.mjs";
import { d1Exec, d1Sql, startWorkers } from "./harness.mjs";
import { PASSWORD_HASH, withProof } from "./owner-proof.mjs";

const { SHAPES, ...rest } = gen;
const lists = Object.fromEntries(Object.entries(rest).filter(([, v]) => Array.isArray(v)));
const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const SESSION = randomBytes(32).toString("base64url");
const ACCOUNT = "00000000000000000000000000000000";
const tok = () => `cfut_${randomBytes(24).toString("hex")}`;
// Test values, accepted only by the fake.
const ONE = tok();
const OLD_UPD = tok();
const OLD_STATS = tok();
const BYSTANDER = tok();
const ALL = [ONE, OLD_UPD, OLD_STATS, BYSTANDER];
const MARKER = "INSERT INTO settings (key, value_json, updated_at) VALUES ('stats_token_id', '\"stats-id\"', 0) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;";
const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', ${PASSWORD_HASH}, NULL, ${T}, ${T});`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + 86_400_000});`,
  `INSERT INTO settings (key, value_json, updated_at) VALUES ('admin_updates', 'true', ${T});`,
].join("\n");

let fake, old, fresh, one;
const answers = [];

before(async () => {
  fake = await startFake();
  const vars = { PLUMBLOG_TEST_UPDATE_BASE: fake.url, PLUMBLOG_TEST_RELEASE_KEY: makeKey().pub };
  [old, fresh, one] = await startWorkers([
    // A blog from before #908: both minted tokens stored, the stats one's id in D1.
    { seedSql: `${seedSql}\n${MARKER}`, vars: { ...vars, UPDATE_TOKEN: OLD_UPD, STATS_READ_TOKEN: OLD_STATS, STATS_ACCOUNT_ID: ACCOUNT } },
    { seedSql, vars },
    // A blog with the one token (and a leftover updater token).
    { seedSql, vars: { ...vars, CLOUDFLARE_TOKEN: ONE, UPDATE_TOKEN: OLD_UPD } },
  ]);
});
after(async () => {
  await Promise.all([old?.stop(), fresh?.stop(), one?.stop()]);
  await fake?.close();
});

beforeEach(() => {
  const cf = fake.state.cf;
  cf.token = ONE;
  cf.secrets = { UPDATE_TOKEN: OLD_UPD, STATS_READ_TOKEN: OLD_STATS, STATS_ACCOUNT_ID: ACCOUNT };
  cf.tokens = {
    [ONE]: { id: "one-id", status: "active" },
    // The name `blog` gives the updater token it mints (crates/cli/src/narrow_secrets.rs).
    [OLD_UPD]: { id: "upd-id", status: "active", account: ACCOUNT, name: "plumblog plumblog-dev updater" },
    [OLD_STATS]: { id: "stats-id", status: "active", account: ACCOUNT, name: "plumblog plumblog-dev stats" },
    [BYSTANDER]: { id: "bystander-id", status: "active", account: ACCOUNT },
  };
  cf.revoked = [];
  delete cf.tokenEditors;
  delete cf.tokenApiDown;
  for (const k of ["failSecretPut", "noD1", "noAnalytics", "permDown"]) delete cf[k];
  fake.calls.length = 0;
  d1Exec(old.state, MARKER);
});

async function call(on, body, method = "PUT", path = "/update/token") {
  const headers = { cookie: `__Host-plumblog_session=${SESSION}`, origin: on.url };
  body = withProof(path, body);
  if (body) headers["content-type"] = "application/json";
  const res = await fetch(`${on.url}/api/v1${path}`, { method, headers, body: body ? JSON.stringify(body) : undefined });
  const text = await res.text();
  answers.push(text);
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
const save = (on, token = ONE) => call(on, { token, remember: true });
const marker = (w) => d1Sql(w.state, "SELECT value_json FROM settings WHERE key = 'stats_token_id'").map((r) => r.value_json);
const tokenCalls = () => fake.calls.filter((c) => /\/tokens(\/|$)/.test(c.path));
const bearerOf = (c) => String(c.headers.authorization).slice("Bearer ".length);

test("save stores one secret, then revokes exactly the two minted ids, by id, with the new token", async () => {
  const r = await save(old);
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(r.json, { remember_token: true, old_tokens_kept: [], old_token_left: null, stats_stopped: false });
  assert.deepEqual(checkShape(SHAPES, lists, "update_token", r.json), []);
  assert.deepEqual(fake.state.cf.secrets, { STATS_ACCOUNT_ID: ACCOUNT, CLOUDFLARE_TOKEN: ONE });
  assert.deepEqual(fake.state.cf.revoked.sort(), ["stats-id", "upd-id"]);
  assert.ok(fake.state.cf.tokens[BYSTANDER], "an unrelated token is left alone");
  assert.deepEqual(marker(old), []);
  const calls = tokenCalls();
  assert.ok(!calls.some((c) => c.method === "GET" && /\/tokens$/.test(c.path)), "never a list of tokens");
  assert.ok(!fake.calls.some((c) => c.path.includes("permission_groups")), "a strong token is not probed or refused");
  // The old updater token asks about itself, under its account; every delete uses the new token.
  const self = calls.find((c) => bearerOf(c) === OLD_UPD);
  assert.equal(self.path, `/client/v4/accounts/${ACCOUNT}/tokens/verify`);
  // Its name is read by that one id, with the new token, before it is revoked.
  const named = calls.filter((c) => c.method === "GET" && c.path === `/client/v4/accounts/${ACCOUNT}/tokens/upd-id`);
  assert.deepEqual(named.map(bearerOf), [ONE]);
  const deletes = calls.filter((c) => c.method === "DELETE");
  assert.deepEqual(deletes.map((c) => c.path.split("/").at(-1)).sort(), ["stats-id", "upd-id"]);
  assert.ok(deletes.every((c) => bearerOf(c) === ONE));
  // Order: the new secret is written before any revoke, old secrets deleted only after.
  const at = (f) => fake.calls.findIndex(f);
  const put = at((c) => c.method === "PUT" && c.path.endsWith("/secrets") && JSON.parse(c.body).name === "CLOUDFLARE_TOKEN");
  const firstRevoke = at((c) => c.method === "DELETE" && c.path.includes("/tokens/"));
  const firstDrop = at((c) => c.method === "DELETE" && c.path.includes("/secrets/"));
  assert.ok(put >= 0 && put < firstRevoke && firstRevoke < firstDrop, `${put} ${firstRevoke} ${firstDrop}`);
});

test("an updater token the owner made (another name): its secret goes, the token is never revoked", async () => {
  for (const name of ["my own token", "plumblog other-blog updater"]) {
    fake.state.cf.tokens[OLD_UPD].name = name;
    fake.state.cf.secrets.UPDATE_TOKEN = OLD_UPD;
    fake.state.cf.revoked = [];
    const r = await save(old);
    assert.deepEqual(r.json.old_tokens_kept, [], name);
    assert.equal(r.json.old_token_left, name, "the owner is told which token stays");
    assert.deepEqual(checkShape(SHAPES, lists, "update_token", r.json), []);
    assert.ok(fake.state.cf.tokens[OLD_UPD], `${name}: still on Cloudflare`);
    assert.equal(fake.state.cf.secrets.UPDATE_TOKEN, undefined, name);
    assert.ok(!fake.state.cf.revoked.includes("upd-id"), name);
    d1Exec(old.state, MARKER);
  }
  // A name that holds a token is never sent back as it is.
  fake.state.cf.tokens[OLD_UPD].name = `copy of ${OLD_UPD}`;
  fake.state.cf.secrets.UPDATE_TOKEN = OLD_UPD;
  assert.ok(!(await save(old)).text.includes(OLD_UPD));
});

test("the new token must read D1, and Analytics while a stats token is stored; a refusal stores and revokes nothing", async () => {
  const before = JSON.stringify(fake.state.cf.secrets);
  for (const [flag, code] of [["noD1", "update.token_needs_d1"], ["noAnalytics", "update.token_needs_analytics"], ["permDown", "update.cloudflare_error"]]) {
    fake.state.cf[flag] = true;
    const r = await save(old);
    assert.equal(r.json.error, code, `${flag}: ${r.text}`);
    assert.equal(r.status, flag === "permDown" ? 502 : 400, flag);
    delete fake.state.cf[flag];
  }
  assert.equal(JSON.stringify(fake.state.cf.secrets), before);
  assert.ok(!fake.calls.some((c) => c.method !== "GET" && !c.path.endsWith("/analytics_engine/sql")), "nothing written or revoked");
  const sql = fake.calls.find((c) => c.path.endsWith("/analytics_engine/sql"));
  assert.equal(sql.body, "SHOW TABLES");
  // No stats token stored: Analytics is not asked.
  fake.state.cf.secrets = {};
  fake.state.cf.noAnalytics = true;
  const fine = await save(fresh);
  assert.equal(fine.status, 200, fine.text);
});

test("a failed STATS_ACCOUNT_ID write leaves the token unstored", async () => {
  fake.state.cf.secrets = { STATS_READ_TOKEN: OLD_STATS };
  fake.state.cf.failSecretPut = "STATS_ACCOUNT_ID";
  const r = await save(fresh);
  assert.equal(r.json.error, "update.cloudflare_error", r.text);
  assert.deepEqual(fake.state.cf.secrets, { STATS_READ_TOKEN: OLD_STATS });
});

test("forget keeps the old stats read token: a blog from before #908 keeps its statistics", async () => {
  fake.state.cf.secrets = { STATS_READ_TOKEN: OLD_STATS };
  const r = await call(fresh, { token: ONE, remember: false });
  assert.deepEqual([r.status, r.json], [200, { remember_token: false, old_tokens_kept: [], old_token_left: null, stats_stopped: false }], r.text);
  assert.deepEqual(fake.state.cf.secrets, { STATS_READ_TOKEN: OLD_STATS });
  assert.deepEqual(fake.state.cf.revoked, []);
});

test("forget on an unmigrated blog: its updater token goes, never revoked by itself; stats stays", async () => {
  fake.state.cf.token = OLD_UPD;
  const r = await call(old, { remember: false });
  assert.deepEqual([r.status, r.json], [200, { remember_token: false, old_tokens_kept: [], old_token_left: null, stats_stopped: false }], r.text);
  assert.deepEqual(fake.state.cf.secrets, { STATS_READ_TOKEN: OLD_STATS, STATS_ACCOUNT_ID: ACCOUNT });
  assert.deepEqual(fake.state.cf.revoked, []);
  assert.deepEqual(marker(old), ['"stats-id"'], "the stats token's id stays for the next save");
  assert.ok(hasStatsToken(fake.state.cf.secrets), "the stats cron gate stays open");
});

test("forget on a migrated blog with stats: stats_stopped, and the stats cron gate closes", async () => {
  fake.state.cf.secrets = { CLOUDFLARE_TOKEN: ONE, STATS_ACCOUNT_ID: ACCOUNT };
  assert.ok(hasStatsToken(fake.state.cf.secrets));
  const r = await call(one, { remember: false });
  assert.deepEqual([r.status, r.json], [200, { remember_token: false, old_tokens_kept: [], old_token_left: null, stats_stopped: true }], r.text);
  assert.deepEqual(checkShape(SHAPES, lists, "update_token", r.json), []);
  assert.deepEqual(fake.state.cf.secrets, { STATS_ACCOUNT_ID: ACCOUNT });
  assert.ok(!hasStatsToken(fake.state.cf.secrets), "the stats cron gate is closed");
});

test("forget a token that may not revoke: the minted updater is named for the owner to delete", async () => {
  fake.state.cf.secrets = { CLOUDFLARE_TOKEN: ONE, UPDATE_TOKEN: OLD_UPD };
  fake.state.cf.tokenEditors = [];
  const r = await call(one, { remember: false });
  assert.deepEqual([r.status, r.json], [200, { remember_token: false, old_tokens_kept: [], old_token_left: "plumblog plumblog-dev updater", stats_stopped: false }], r.text);
  assert.deepEqual(fake.state.cf.secrets, {}, "forgotten all the same");
  assert.deepEqual(fake.state.cf.revoked, []);
});

test("after migration, a replace still checks Analytics while stats is connected (STATS_ACCOUNT_ID)", async () => {
  assert.equal((await save(old)).status, 200);
  const migrated = JSON.stringify(fake.state.cf.secrets);
  assert.equal(fake.state.cf.secrets.STATS_READ_TOKEN, undefined);
  fake.state.cf.noAnalytics = true;
  fake.calls.length = 0;
  const r = await save(old);
  assert.deepEqual([r.status, r.json.error], [400, "update.token_needs_analytics"], r.text);
  assert.equal(JSON.stringify(fake.state.cf.secrets), migrated, "nothing changed");
  assert.ok(!fake.calls.some((c) => c.method !== "GET" && !c.path.endsWith("/analytics_engine/sql")), "nothing written or revoked");
});

test("a stats token id under another name (a restored row) is never revoked, and named", async () => {
  fake.state.cf.tokens[OLD_STATS].name = "plumblog other-blog stats";
  const r = await save(old);
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(r.json, { remember_token: true, old_tokens_kept: [], old_token_left: "plumblog other-blog stats", stats_stopped: false });
  assert.deepEqual(fake.state.cf.revoked, ["upd-id"]);
  assert.ok(fake.state.cf.tokens[OLD_STATS], "still on Cloudflare");
  assert.equal(fake.state.cf.secrets.STATS_READ_TOKEN, undefined);
  assert.deepEqual(marker(old), []);
});

test("pasting the old updater token as the one token: it is kept, not revoked", async () => {
  fake.state.cf.token = OLD_UPD;
  const r = await save(old, OLD_UPD);
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(r.json.old_tokens_kept, []);
  assert.deepEqual(fake.state.cf.revoked, ["stats-id"]);
  assert.ok(fake.state.cf.tokens[OLD_UPD]);
  assert.deepEqual(fake.state.cf.secrets, { STATS_ACCOUNT_ID: ACCOUNT, CLOUDFLARE_TOKEN: OLD_UPD });
});

test("a token that may not edit tokens: saved, old ones kept and reported, the next save retries", async () => {
  fake.state.cf.tokenEditors = [];
  const from = old.log().length;
  const r = await save(old);
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(r.json, { remember_token: true, old_tokens_kept: ["updater", "stats"], old_token_left: null, stats_stopped: false });
  assert.equal(fake.state.cf.secrets.CLOUDFLARE_TOKEN, ONE);
  assert.equal(fake.state.cf.secrets.UPDATE_TOKEN, OLD_UPD);
  assert.equal(fake.state.cf.secrets.STATS_READ_TOKEN, OLD_STATS);
  assert.deepEqual(marker(old), ['"stats-id"']);
  assert.deepEqual(fake.state.cf.revoked, []);
  // Worker output reaches the log a moment after the answer.
  const said = /old updater token not revoked, kept for the next save: HTTP 403/;
  for (let i = 0; i < 40 && !said.test(old.log().slice(from)); i++) await new Promise((ok) => setTimeout(ok, 50));
  assert.match(old.log().slice(from), said);
  delete fake.state.cf.tokenEditors;
  const again = await save(old);
  assert.deepEqual(again.json.old_tokens_kept, []);
  assert.deepEqual(fake.state.cf.revoked.sort(), ["stats-id", "upd-id"]);
});

test("Cloudflare down while verifying the old token: it is kept and reported", async () => {
  fake.state.cf.tokenApiDown = [OLD_UPD];
  const r = await save(old);
  assert.deepEqual(r.json.old_tokens_kept, ["updater"]);
  assert.equal(fake.state.cf.secrets.UPDATE_TOKEN, OLD_UPD);
  assert.deepEqual(fake.state.cf.revoked, ["stats-id"]);
});

test("old tokens already invalid, expired or gone: only their secrets are deleted", async () => {
  delete fake.state.cf.tokens[OLD_STATS];
  fake.state.cf.tokens[OLD_UPD].status = "expired";
  const r = await save(old);
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(r.json.old_tokens_kept, []);
  assert.deepEqual(fake.state.cf.secrets, { STATS_ACCOUNT_ID: ACCOUNT, CLOUDFLARE_TOKEN: ONE });
  assert.ok(!tokenCalls().some((c) => c.method === "DELETE" && c.path.endsWith("/upd-id")), "an expired token is not revoked");
  assert.deepEqual(marker(old), []);
  delete fake.state.cf.tokens[OLD_UPD];
  fake.state.cf.secrets.UPDATE_TOKEN = OLD_UPD;
  assert.deepEqual((await save(old)).json.old_tokens_kept, []);
  assert.equal(fake.state.cf.secrets.UPDATE_TOKEN, undefined);
});

test("a failed write revokes nothing; an inactive new token is refused before any write", async () => {
  fake.state.cf.failSecretPut = true;
  const r = await save(old);
  assert.deepEqual([r.status, r.json.error], [502, "update.cloudflare_error"], r.text);
  assert.ok(!tokenCalls().some((c) => c.method === "DELETE"));
  delete fake.state.cf.failSecretPut;
  fake.state.cf.tokens[ONE].status = "disabled";
  fake.calls.length = 0;
  const off = await save(old);
  assert.deepEqual([off.status, off.json.error], [400, "update.token_rejected"], off.text);
  assert.ok(!fake.calls.some((c) => c.method !== "GET"), "nothing written");
  assert.deepEqual(fake.state.cf.revoked, []);
});

test("no old tokens and no stats: one secret stored, nothing to revoke, nothing said", async () => {
  fake.state.cf.secrets = {};
  const r = await save(fresh);
  assert.deepEqual(r.json, { remember_token: true, old_tokens_kept: [], old_token_left: null, stats_stopped: false });
  // No account id: it would make every later replace ask for Analytics on a blog without stats.
  assert.deepEqual(fake.state.cf.secrets, { CLOUDFLARE_TOKEN: ONE });
  assert.ok(tokenCalls().every((c) => bearerOf(c) === ONE && c.method === "GET"), JSON.stringify(tokenCalls().map((c) => c.path)));
  // With stats connected, the account id goes first: a failed write never follows a stored token.
  fake.state.cf.secrets = { STATS_READ_TOKEN: OLD_STATS };
  const from = fake.calls.length;
  assert.equal((await save(fresh)).status, 200);
  const puts = fake.calls.slice(from).filter((c) => c.method === "PUT" && c.path.endsWith("/secrets")).map((c) => JSON.parse(c.body).name);
  assert.deepEqual(puts, ["STATS_ACCOUNT_ID", "CLOUDFLARE_TOKEN"]);
});

test("the one token is read first, the old one is the fallback; the module is handed both", async () => {
  const s = await call(one, null, "GET", "/update");
  assert.equal(s.json.remember_token, true);
  const from = one.log().length;
  fake.state.cf.secrets = { CLOUDFLARE_TOKEN: ONE, UPDATE_TOKEN: OLD_UPD, STATS_READ_TOKEN: OLD_STATS };
  const forget = await call(one, { remember: false });
  assert.deepEqual([forget.status, forget.json], [200, { remember_token: false, old_tokens_kept: [], old_token_left: null, stats_stopped: false }], forget.text);
  assert.deepEqual(fake.state.cf.secrets, { STATS_READ_TOKEN: OLD_STATS }, "remove deletes the updater's token secrets, not the old stats one");
  assert.deepEqual(fake.state.cf.revoked, ["upd-id"], "remove revokes the updater token blog minted, as a save does");
  assert.ok(fake.calls.filter((c) => c.path.includes("/secrets")).every((c) => bearerOf(c) === ONE), "the one token, not the old one");
  assert.match(one.log().slice(from), /env=CF_ACCOUNT_ID,CF_SCRIPT_NAME,CLOUDFLARE_TOKEN,DB,MEDIA,UPDATE_TOKEN$/m);
  const legacy = await call(old, null, "GET", "/update");
  assert.equal(legacy.json.remember_token, true, "an old blog's updater token still counts");
});

/** The save or forget in-process with a stats marker whose `head` is `head`; the fake Cloudflare answers. */
async function direct(fields, head) {
  const cf = fake.state.cf;
  const bucket = { get: async () => null, put: async () => ({ etag: "e" }), head };
  const env = { CF_ACCOUNT_ID: ACCOUNT, CF_SCRIPT_NAME: cf.script, MEDIA: bucket };
  const out = await tokenCall({ env, fields, requestId: "r", now: Date.now(), log: "[t]", bases: { cloudflare: `${fake.url}/client/v4` } });
  answers.push(JSON.stringify(out));
  return out;
}
const writes = () => fake.calls.filter((c) => c.method !== "GET" && !c.path.endsWith("/analytics_engine/sql"));
const on = async (key) => (key === "plugins/on/stats" ? { key } : null);
const broken = async () => {
  throw new Error("R2 down");
};

test("stats plugin on, not connected yet: a save without Analytics is refused, nothing changed", async () => {
  Object.assign(fake.state.cf, { secrets: {}, noAnalytics: true });
  const out = await direct({ token: ONE, remember: true }, on);
  assert.equal(out.error, "update.token_needs_analytics", JSON.stringify(out));
  assert.deepEqual(fake.state.cf.secrets, {});
  assert.deepEqual(writes(), [], "nothing written or revoked");
});

test("stats marker unreadable: a save is refused, even with Analytics; forget still works", async () => {
  fake.state.cf.secrets = {};
  const out = await direct({ token: ONE, remember: true }, broken);
  assert.equal(out.error, "update.state_unreadable", JSON.stringify(out));
  assert.deepEqual(fake.state.cf.secrets, {});
  assert.deepEqual(writes(), [], "nothing written or revoked");
  fake.state.cf.secrets = { CLOUDFLARE_TOKEN: ONE, STATS_ACCOUNT_ID: ACCOUNT };
  const gone = await direct({ token: ONE, remember: false }, broken);
  assert.deepEqual(gone.body, { remember_token: false, old_tokens_kept: [], old_token_left: null, stats_stopped: true }, JSON.stringify(gone));
  assert.deepEqual(fake.state.cf.secrets, { STATS_ACCOUNT_ID: ACCOUNT });
});

test("no token in any answer, log line or log row", () => {
  for (const w of [old, fresh, one]) {
    const texts = [answers.join("\n"), w.log(), JSON.stringify(d1Sql(w.state, "SELECT * FROM system_log"))];
    for (const t of texts) for (const secret of ALL) assert.ok(!t.includes(secret), "a token leaked");
  }
});
