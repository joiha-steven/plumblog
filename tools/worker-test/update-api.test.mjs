// The admin updater's status and token routes (#457) on the real Worker, against a fake GitHub
// and Cloudflare API (fake-update.mjs) and releases signed with a test minisign key: who may
// call them, every reason a release is not offered, the 15-minute cache, and the token
// checked, stored as a secret, forgotten, and never echoed or logged. The work is JS
// (crates/worker/js/update-*.mjs) behind the wasm's owner, session and CSRF checks; these
// tests also prove what the wasm hands over (never a cookie or Authorization header).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { after, before, test } from "node:test";

import * as gen from "../../web/admin/src/api/model.gen.ts";
import { checkShape } from "../shape-check.mjs";
import { bump, makeKey, makeRelease, startFake } from "./fake-update.mjs";
import { d1Sql, r2File, startWorker, startWorkers, wrangler } from "./harness.mjs";
import { PASSWORD_HASH, withProof } from "./owner-proof.mjs";

const { SHAPES, ...rest } = gen;
const lists = Object.fromEntries(Object.entries(rest).filter(([, v]) => Array.isArray(v)));

const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER_TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const OWNER_SESSION = randomBytes(32).toString("base64url");
const WRITER_SESSION = randomBytes(32).toString("base64url");
const seedSql = [
  "INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES " +
    `(1, 'olga', 'olga', 'Olga', 'owner', ${PASSWORD_HASH}, NULL, ${T}, ${T}), (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 'owner', '${sha(OWNER_TOKEN)}', 'owner', ${T}, NULL, NULL);`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER_SESSION)}', 1, ${T}, ${T + 86_400_000}), ('${sha(WRITER_SESSION)}', 2, ${T}, ${T + 86_400_000});`,
  `INSERT INTO settings (key, value_json, updated_at) VALUES ('admin_updates', 'true', ${T});`,
].join("\n");
// A Cloudflare token as the owner pastes it (test value, accepted only by the fake).
const CF_TOKEN = `cfut_${randomBytes(24).toString("hex")}`;
const STORED_TOKEN = `cfut_${randomBytes(24).toString("hex")}`;

const key = makeKey();
const otherKey = makeKey();
let fake, w, noDeploy, remembered, running, noDeployVars;

before(async () => {
  fake = await startFake();
  const vars = { PLUMBLOG_TEST_UPDATE_BASE: fake.url, PLUMBLOG_TEST_RELEASE_KEY: key.pub };
  // A site deployed before `blog deploy` added the account bindings.
  noDeployVars = { ...vars, CF_ACCOUNT_ID: "not-an-account" };
  // One at a time (harness.mjs startWorkers): concurrent cold starts on CI miss the ready window, as limit-key.test.mjs found.
  [w, noDeploy, remembered] = await startWorkers([
    { seedSql, vars },
    { seedSql, vars: noDeployVars },
    { seedSql, vars: { ...vars, UPDATE_TOKEN: STORED_TOKEN } },
  ]);
  fake.state.release = null;
  running = (await status()).json.running.version;
});
after(async () => {
  await Promise.all([w?.stop(), noDeploy?.stop(), remembered?.stop()]);
  await fake?.close();
});

async function call(method, path, { session = OWNER_SESSION, token, body, on = w, origin = on.url } = {}) {
  const headers = {};
  if (token) headers.authorization = `Bearer ${token}`;
  else if (session) headers.cookie = `__Host-plumblog_session=${session}`;
  if (origin !== null) headers.origin = origin;
  body = withProof(path, body);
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
  for (const [method, path, body] of [["GET", "/update", undefined], ["PUT", "/update/token", { remember: false }], ["POST", "/update/run", { action: "next" }], ["POST", "/update/turnstile", {}]]) {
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
  assert.deepEqual(routes.map((r) => `${r.method} ${r.path}`).sort(), ["GET /api/v1/update", "POST /api/v1/update/probe", "POST /api/v1/update/run", "POST /api/v1/update/token/view", "POST /api/v1/update/turnstile", "PUT /api/v1/update/token"]);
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
  assert.deepEqual(checkShape(SHAPES, lists, "update_status", s), []);
});

test("a write without this site's Origin is refused before the module runs (CSRF)", async () => {
  fake.state.cf.token = CF_TOKEN;
  const n = fake.calls.length;
  for (const origin of [null, "https://evil.example"]) {
    for (const [method, path, body] of [["PUT", "/update/token", { token: CF_TOKEN, remember: true }], ["POST", "/update/run", { action: "start", version: "9.9.9" }]]) {
      const r = await call(method, path, { origin, body });
      assert.deepEqual([r.status, r.json.error], [403, "auth.forbidden"], `${method} ${path} origin ${origin}: ${r.text}`);
    }
  }
  assert.equal(fake.calls.length, n, "no Cloudflare call");
  assert.deepEqual(fake.state.cf.secrets, {});
});

test("the module gets a plain object and four bindings: never the cookie or Authorization header", async () => {
  const from = w.log().length;
  await call("PUT", "/update/token", { body: { remember: false } });
  const lines = w.log().slice(from).split("\n").filter((l) => l.includes("update.handover"));
  assert.ok(lines.length >= 1, w.log().slice(from));
  for (const l of lines) {
    assert.match(l, /update\.handover input=fields,plan,release_key,request_id,route,running,test env=CF_ACCOUNT_ID,CF_SCRIPT_NAME,DB,MEDIA$/);
  }
  assert.ok(!w.log().includes(OWNER_SESSION), "session cookie in Worker output");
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

test("GitHub's API limiting this address: the release page still names the newest release", async () => {
  fake.state.apiLimited = true;
  try {
    const next = bump(running, 1);
    const s = await offer(makeRelease(key, next));
    assert.equal(s.latest.version, next, JSON.stringify(s));
    assert.equal(s.available, true, "the files are still checked and the update is offered");
    assert.equal(s.latest.published_at, 0, "no date or notes without the API");
    // The call carries our User-Agent: GitHub answers 403 to a request without one.
    const api = fake.calls.filter((c) => c.path === "/repos/joiha-steven/plumblog/releases/latest").at(-1);
    assert.equal(api.headers["user-agent"], "plumblog-updater");
    // Both the API and the page failing is still "unreachable".
    fake.state.pageDown = true;
    const down = await offer(makeRelease(key, next));
    assert.deepEqual([down.available, down.blocked, down.latest], [false, "github_unreachable", null]);
  } finally {
    fake.state.apiLimited = false;
    fake.state.pageDown = false;
  }
});

test("a Worker without the account bindings still says to run blog deploy once, but finds itself to store a token (#954)", async () => {
  fake.state.release = makeRelease(key, bump(running, 1));
  const s = await status({ on: noDeploy });
  assert.equal(s.status, 200, s.text);
  assert.deepEqual([s.json.available, s.json.blocked], [true, "needs_deploy"]);
  const cf = fake.state.cf;
  cf.token = CF_TOKEN;
  try {
    cf.scripts = { [`${cf.account}/${cf.script}`]: ["another-version"] };
    const lost = await call("PUT", "/update/token", { on: noDeploy, body: { token: CF_TOKEN, remember: true } });
    assert.deepEqual([lost.status, lost.json.error, cf.secrets], [400, "update.account_mismatch", {}], "no proof, nothing stored");
    cf.scripts[`${cf.account}/${cf.script}`].push(s.json.running.version_id);
    const put = await call("PUT", "/update/token", { on: noDeploy, body: { token: CF_TOKEN, remember: true } });
    assert.deepEqual([put.status, cf.secrets], [200, { CLOUDFLARE_TOKEN: CF_TOKEN }], put.text);
  } finally {
    delete cf.scripts;
    cf.token = null;
    cf.secrets = {};
  }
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

  // Cloudflare cannot say whether the token is active: nothing stored.
  fake.state.cf.tokenApiDown = true;
  const unsure = await call("PUT", "/update/token", { body: { token: CF_TOKEN, remember: true } });
  assert.deepEqual([unsure.status, unsure.json.error], [502, "update.cloudflare_error"]);
  delete fake.state.cf.tokenApiDown;
  assert.deepEqual(fake.state.cf.secrets, {}, "nothing stored by a refused token");

  // The one token (#908): a token that can make tokens is stored like any other.
  const ok = await call("PUT", "/update/token", { body: { token: CF_TOKEN, remember: true } });
  assert.equal(ok.status, 200, ok.text);
  assert.deepEqual(ok.json, { remember_token: true, old_tokens_kept: [], old_token_left: null, stats_stopped: false });
  assert.deepEqual(checkShape(SHAPES, lists, "update_token", ok.json), []);
  assert.equal(fake.state.cf.secrets.CLOUDFLARE_TOKEN, CF_TOKEN);
  const put = fake.calls.findLast((c) => c.method === "PUT" && c.body.includes("CLOUDFLARE_TOKEN"));
  assert.equal(put.path, "/client/v4/accounts/00000000000000000000000000000000/workers/scripts/plumblog-dev/secrets");
  assert.deepEqual(JSON.parse(put.body), { name: "CLOUDFLARE_TOKEN", text: CF_TOKEN, type: "secret_text" });
  fake.state.cf.secrets = {};

  // Forget on a Worker with nothing stored: nothing to delete, no call.
  const n = fake.calls.length;
  const forget = await call("PUT", "/update/token", { body: { remember: false } });
  assert.deepEqual([forget.status, forget.json], [200, { remember_token: false, old_tokens_kept: [], old_token_left: null, stats_stopped: false }]);
  assert.equal(fake.calls.length, n);

  const log = d1Sql(w.state, "SELECT kind, detail FROM system_log WHERE detail LIKE '%update.token%'");
  assert.ok(log.some((r) => r.kind === "settings.changed" && r.detail.includes("update.token_remember")), JSON.stringify(log));
  for (const [what, text] of [["log rows", JSON.stringify(d1Sql(w.state, "SELECT * FROM system_log"))], ["Worker output", w.log()]]) {
    assert.ok(!text.includes(CF_TOKEN) && !text.includes(wrong), `token in ${what}`);
  }
  for (const r of [missing, malformed, rejected, mismatch, ok]) assert.ok(!r.text.includes(CF_TOKEN) && !r.text.includes(wrong));
  // R2: the updater's objects are under its prefix, and no stored byte (R2, D1, cache) holds a token.
  const keys = new DatabaseSync(r2File(w.state), { readOnly: true }).prepare("SELECT key FROM _mf_objects WHERE key LIKE '_plumblog/update/%'").all().map((r) => r.key);
  assert.ok(keys.includes("_plumblog/update/latest.json"), JSON.stringify(keys));
  for (const f of filesUnder(w.state)) {
    const text = readFileSync(f).toString("latin1");
    assert.ok(!text.includes(CF_TOKEN) && !text.includes(wrong), `token in stored file ${f}`);
  }
});

test("a secret change is refused while the newest upload is not the version live at 100% (a rolled back canary)", async () => {
  fake.state.cf.token = CF_TOKEN;
  const secretWrites = () => fake.calls.filter((c) => c.path.includes("/secrets") && c.method !== "GET").length;
  const before = { secrets: { ...fake.state.cf.secrets }, writes: secretWrites() };
  // A canary uploaded after the live version, then rolled back: Cloudflare refuses a secret change (10215).
  fake.state.cf.versions.push({ id: "0bad0bad-0000-4000-8000-0000000000aa" });
  try {
    const remember = await call("PUT", "/update/token", { body: { token: CF_TOKEN, remember: true } });
    assert.deepEqual([remember.status, remember.json], [409, { error: "update.newest_not_live" }], remember.text);
    fake.state.cf.token = STORED_TOKEN;
    const forget = await call("PUT", "/update/token", { on: remembered, body: { remember: false } });
    fake.state.cf.token = CF_TOKEN;
    assert.deepEqual([forget.status, forget.json], [409, { error: "update.newest_not_live" }], forget.text);
    // A split deployment (a canary at 0% next to the live version) is refused the same way.
    fake.state.cf.versions.pop();
    fake.state.cf.deployments.push({ strategy: "percentage", versions: [{ percentage: 100, version_id: fake.state.cf.baseVersionId }, { percentage: 0, version_id: "c" }] });
    const split = await call("PUT", "/update/token", { body: { token: CF_TOKEN, remember: true } });
    assert.deepEqual([split.status, split.json], [409, { error: "update.newest_not_live" }], split.text);
    assert.equal(secretWrites(), before.writes, "no secret written or deleted");
    assert.deepEqual(fake.state.cf.secrets, before.secrets);
  } finally {
    fake.state.cf.deployments.pop();
  }
  // The live version is the newest again: forgetting works.
  fake.state.cf.secrets.UPDATE_TOKEN = STORED_TOKEN;
  fake.state.cf.token = STORED_TOKEN;
  const forget = await call("PUT", "/update/token", { on: remembered, body: { remember: false } });
  assert.deepEqual([forget.status, forget.json], [200, { remember_token: false, old_tokens_kept: [], old_token_left: null, stats_stopped: false }], forget.text);
  assert.equal(fake.state.cf.secrets.UPDATE_TOKEN, undefined);
  fake.state.cf.token = CF_TOKEN;
});

test("an update that is running blocks token changes (run_busy) and shows in the status", async () => {
  const run = { id: "r1", version: "9.9.9", from_version: running, step: "upload_assets", status: "running", detail: { files_done: 5, files_total: 9 }, error: null, bookmark: null, previous_version_id: "v-old", assets_jwt: "secret-jwt" };
  // R2 is written while no Worker holds the state: stop, put, start again on the same state.
  const state = noDeploy.state;
  await noDeploy.stop({ keepState: true });
  const file = join(state, "run.json");
  writeFileSync(file, JSON.stringify(run));
  wrangler(["r2", "object", "put", "plumblog-dev/_plumblog/update/run.json", "--file", file, "--local", "--persist-to", state]);
  noDeploy = await startWorker({ state, vars: noDeployVars });
  const r = await call("PUT", "/update/token", { on: noDeploy, body: { token: CF_TOKEN, remember: true } });
  assert.deepEqual([r.status, r.json], [409, { error: "update.run_busy" }], r.text);
  fake.state.release = null;
  const s = await status({ on: noDeploy });
  const { assets_jwt: _, ...shown } = run;
  assert.deepEqual(s.json.run, { ...shown, index: 4, total: 12, migrated: false, can_cancel: true, can_roll_back: false, can_dismiss: false, can_abandon: false, probe: null }, "the public run, without its secrets");
});

function filesUnder(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? filesUnder(join(dir, e.name)) : [join(dir, e.name)]));
}

test("Allow updates from the admin: off on a new site, session only, and it holds back only a start and a stored token", async () => {
  // A site that never touched the switch (the others in this file seed it on).
  const fresh = await startWorker({ seedSql: seedSql.replace(/INSERT INTO settings[^\n]*\n?/, ""), vars: { PLUMBLOG_TEST_UPDATE_BASE: fake.url, PLUMBLOG_TEST_RELEASE_KEY: key.pub } });
  try {
    const s = await call("GET", "/update", { on: fresh });
    assert.deepEqual([s.status, s.json.admin_updates], [200, false], s.text);
    const refused = (r) => assert.deepEqual([r.status, r.json], [403, { error: "update.admin_disabled" }], r.text);
    refused(await call("POST", "/update/run", { on: fresh, body: { action: "start", version: bump(running, 1), token: CF_TOKEN } }));
    refused(await call("PUT", "/update/token", { on: fresh, body: { token: CF_TOKEN, remember: true } }));
    // The ways out stay open: forgetting a token, and every action on a run that already exists.
    assert.equal((await call("PUT", "/update/token", { on: fresh, body: { remember: false } })).status, 200);
    for (const action of ["next", "cancel", "rollback", "dismiss", "abandon"]) {
      const r = await call("POST", "/update/run", { on: fresh, body: { action } });
      assert.notEqual(r.json?.error, "update.admin_disabled", `${action}: ${r.text}`);
    }
    // A token never turns it on; a bad value is a 400; the owner's session does.
    const viaToken = await call("PUT", "/settings/admin_updates", { on: fresh, token: OWNER_TOKEN, body: { value: true } });
    assert.deepEqual([viaToken.status, viaToken.json.error], [403, "auth.forbidden"], viaToken.text);
    assert.equal((await call("PUT", "/settings/admin_updates", { on: fresh, body: { value: "yes" } })).status, 400);
    assert.equal((await call("PUT", "/settings/admin_updates", { on: fresh, session: WRITER_SESSION, body: { value: true } })).status, 403);
    assert.equal((await call("PUT", "/settings/admin_updates", { on: fresh, body: { value: true } })).status, 204);
    assert.equal((await call("GET", "/update", { on: fresh })).json.admin_updates, true);
    const started = await call("POST", "/update/run", { on: fresh, body: { action: "start", version: bump(running, 1) } });
    assert.equal(started.json.error, "update.token_missing", "past the switch, the next check answers");
    assert.equal((await call("PUT", "/settings/admin_updates", { on: fresh, body: { value: false } })).status, 204);
    refused(await call("POST", "/update/run", { on: fresh, body: { action: "start", version: bump(running, 1), token: CF_TOKEN } }));
  } finally {
    await fresh.stop();
  }
});
