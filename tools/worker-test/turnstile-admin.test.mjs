// POST /api/v1/update/turnstile (issue #954) on the real Worker, as a blog made with the Deploy to
// Cloudflare button has it: no account or script name in its environment, no bot check. The
// owner stores a token, turns the bot check on, and a comment is accepted. The Worker is
// started again where Cloudflare would have deployed a stored secret. What the module does with
// each Cloudflare answer is turnstile-module.test.mjs.

import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { after, before, test } from "node:test";

import * as gen from "../../web/admin/src/api/model.gen.ts";
import { checkShape } from "../shape-check.mjs";
import { makeKey, startFake } from "./fake-update.mjs";
import { startWorker } from "./harness.mjs";
import { PASSWORD_HASH, withProof } from "./owner-proof.mjs";

const { SHAPES, ...rest } = gen;
const lists = Object.fromEntries(Object.entries(rest).filter(([, v]) => Array.isArray(v)));
const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER = randomBytes(32).toString("base64url");
const WRITER = randomBytes(32).toString("base64url");
const API_TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
// A test value, accepted only by the fake.
const CF_TOKEN = `cfut_${randomBytes(24).toString("hex")}`;
const PRESS = "/update/turnstile";
/** What a press that changed nothing answers: the version that took it is the one that runs. */
const nothing = () => ({ widget_created: false, host_added: false, secret_stored: false, site_key_stored: false, version_id: cf.scripts[`${cf.account}/${cf.script}`][0] });

let fake, cf, verify, w;
const answers = [];
const logs = [];

/** Starts (or restarts, on the same database) the Worker with what Cloudflare holds for it now. */
async function deploy(more = {}) {
  const state = w?.state ?? null;
  if (w) {
    logs.push(w.log());
    await w.stop({ keepState: true });
  }
  const vars = { PLUMBLOG_TEST_UPDATE_BASE: fake.url, PLUMBLOG_TEST_RELEASE_KEY: makeKey().pub, TURNSTILE_VERIFY_URL: `http://127.0.0.1:${verify.address().port}/`, CF_ACCOUNT_ID: "", CF_SCRIPT_NAME: "", ...cf.secrets, ...more };
  w = await startWorker({ state, vars });
  const version = (await fetch(`${w.url}/healthz`)).headers.get("x-plumblog-version");
  cf.scripts = { [`${cf.account}/${cf.script}`]: [version] };
  w.exec(`INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('origin', '"${w.url}"', 0)`);
}

before(async () => {
  fake = await startFake();
  cf = fake.state.cf;
  Object.assign(cf, { token: CF_TOKEN, widgets: [] });
  // siteverify: the token passes only with the secret of the widget the page shows.
  verify = createServer((req, res) => {
    let data = "";
    req.on("data", (d) => (data += d));
    req.on("end", () => {
      const widget = cf.widgets.find((x) => x.secret === new URLSearchParams(data).get("secret"));
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ success: widget !== undefined && widget.sitekey === siteKey(), hostname: "127.0.0.1" }));
    });
  });
  await new Promise((ok) => verify.listen(0, "127.0.0.1", ok));
  await deploy();
  assert.equal((await fetch(`${w.url}/__seed`, { method: "POST" })).status, 200);
  w.exec(
    [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (901, 'olga', 'olga', 'Olga', 'owner', ${PASSWORD_HASH}, NULL, ${T}, ${T}), (902, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER)}', 901, ${T}, ${T + 86_400_000}), ('${sha(WRITER)}', 902, ${T}, ${T + 86_400_000});`,
      `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (901, 'o', '${sha(API_TOKEN)}', 'owner', ${T}, NULL, NULL);`,
      `INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'true', 0), ('origin', '"${w.url}"', 0);`,
      "DELETE FROM settings WHERE key IN ('turnstile_site_key', 'admin_updates');",
      "UPDATE posts SET comments_enabled = 1 WHERE slug = 'first-post';",
      "UPDATE site SET content_version = content_version + 1;",
    ].join("\n"),
  );
});
after(async () => {
  await w?.stop();
  verify?.close();
  await fake?.close();
});

async function call(method, path, body, { session = OWNER, bearer = null, origin = w.url, proof = true } = {}) {
  const headers = { ...(origin ? { origin } : {}), ...(bearer ? { authorization: `Bearer ${bearer}` } : session ? { cookie: `__Host-plumblog_session=${session}` } : {}) };
  if (proof) body = withProof(path, body);
  if (body) headers["content-type"] = "application/json";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: body ? JSON.stringify(body) : undefined });
  const text = await res.text();
  answers.push(text);
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
const press = (body = {}, opts) => call("POST", PRESS, body, opts);
const siteKey = () => w.query("SELECT value_json AS v FROM settings WHERE key = 'turnstile_site_key'").map((r) => JSON.parse(r.v))[0] ?? null;
const version = () => w.query("SELECT content_version AS v FROM site WHERE id = 1")[0].v;
const setup = async () => (await call("GET", "/comments/setup")).json;
const state = async () => (await setup()).turnstile;
const cfWrites = () => fake.calls.filter((c) => c.method !== "GET");
let client = 0;
async function comment() {
  const res = await fetch(`${w.url}/first-post/comments`, {
    method: "POST",
    redirect: "manual",
    headers: { "content-type": "application/x-www-form-urlencoded", "cf-connecting-ip": `10.9.0.${++client}` },
    body: new URLSearchParams({ name: "Reader", body: "Hello", "cf-turnstile-response": "solved" }).toString(),
  });
  await res.arrayBuffer();
  return new URL(res.headers.get("location"), w.url).search;
}
const CLOSED = "?comment=error&code=comments.unavailable";

test("only the owner's own browser session, with the switch on, an address known and a token stored", async () => {
  assert.equal(await comment(), CLOSED, "a button blog refuses comments");
  assert.equal(await state(), "site_key");
  const refused = async (status, code, opts) => {
    const r = await press({}, opts);
    assert.deepEqual([r.status, r.json.error], [status, code], r.text);
  };
  await refused(401, "auth.unauthenticated", { session: null });
  await refused(403, "auth.forbidden", { session: WRITER });
  await refused(403, "auth.forbidden", { bearer: API_TOKEN });
  await refused(403, "auth.forbidden", { origin: "https://evil.example" });
  await refused(403, "auth.forbidden", { origin: null });
  await refused(403, "update.admin_disabled");
  w.exec("INSERT INTO settings (key, value_json, updated_at) VALUES ('admin_updates', 'true', 0)");
  // A session alone is not enough: Turnstile raises the wrong passwords an address gets.
  await refused(403, "auth.reauth_required", { proof: false });
  const wrong = await press({ current_password: randomBytes(32).toString("base64url") });
  assert.deepEqual([wrong.status, wrong.json.error], [401, "auth.invalid_credentials"], wrong.text);
  assert.deepEqual([(await setup()).token_stored, (await setup()).admin_updates], [false, true]);
  await refused(400, "update.token_missing");
  w.exec("DELETE FROM settings WHERE key = 'origin'");
  await refused(503, "settings.origin_missing");
  w.exec(`INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"${w.url}"', 0)`);
  assert.equal(fake.calls.length, 0, "Cloudflare was never asked");
});

// version-moves: UpdateTurnstile
test("save a token, turn the bot check on, and a comment is accepted", async () => {
  const saved = await call("PUT", "/update/token", { token: CF_TOKEN, remember: true });
  assert.equal(saved.status, 200, saved.text);
  assert.deepEqual(cf.secrets, { CLOUDFLARE_TOKEN: CF_TOKEN });
  const [put] = cfWrites();
  assert.equal(put.path, `/client/v4/accounts/${cf.account}/workers/scripts/${cf.script}/secrets`);
  await deploy();

  // The site key cannot be stored: an error, and nothing looks ready.
  w.exec("CREATE TRIGGER no_key BEFORE INSERT ON settings WHEN NEW.key = 'turnstile_site_key' BEGIN SELECT RAISE(ABORT, 'full'); END");
  const v = version();
  const half = await press();
  assert.equal(half.status, 500, half.text);
  assert.deepEqual([siteKey(), await state(), version()], [null, "site_key", v]);
  assert.equal(cf.widgets.length, 1);
  await deploy();
  assert.equal(await comment(), CLOSED, "a secret alone opens nothing");
  w.exec("DROP TRIGGER no_key");

  // The next press finishes it: no second widget, no second secret.
  const n = cfWrites().length;
  const done = await press();
  assert.deepEqual([done.status, done.json], [200, { ...nothing(), site_key_stored: true }], done.text);
  assert.deepEqual(checkShape(SHAPES, lists, "update_turnstile", done.json), []);
  assert.equal(cfWrites().length, n);
  assert.deepEqual([cf.widgets.length, cf.widgets[0].domains, siteKey()], [1, ["127.0.0.1"], cf.widgets[0].sitekey]);
  assert.ok(version() > v, "pages are made again, with the form");
  const now = await setup();
  assert.deepEqual([now.turnstile, now.token_stored, now.version_id], ["ready", true, cf.scripts[`${cf.account}/${cf.script}`][0]]);
  assert.deepEqual(checkShape(SHAPES, lists, "comment_setup", now), []);
  assert.match(await (await fetch(`${w.url}/first-post`)).text(), new RegExp(`data-turnstile="${cf.widgets[0].sitekey}"`));
  assert.equal(await comment(), "?comment=pending");
});

test("pressing again changes nothing, on Cloudflare or here", async () => {
  const [n, v, logged] = [cfWrites().length, version(), w.query("SELECT count(*) AS n FROM system_log")[0].n];
  const again = await press();
  assert.deepEqual([again.status, again.json], [200, nothing()], again.text);
  assert.deepEqual([cfWrites().length, version(), w.query("SELECT count(*) AS n FROM system_log")[0].n], [n, v, logged]);
  // `replace` gives up only a key this account does not have.
  assert.deepEqual((await press({ replace: true })).json, nothing());
  assert.equal((await press({ replace: "yes" })).status, 400);
  assert.equal((await press({ site_key: "x" })).status, 400);
});

test("two presses at once: one works, the other is told to wait, one widget", async () => {
  cf.widgets = [];
  fake.state.delay = 60;
  const both = await Promise.all([press({ replace: true }), press({ replace: true })]);
  fake.state.delay = 0;
  assert.deepEqual(both.map((r) => r.status).sort(), [200, 409], both.map((r) => r.text).join(" "));
  assert.equal(both.find((r) => r.status === 409).json.error, "update.run_busy");
  assert.equal(cf.widgets.length, 1);
  assert.equal(siteKey(), cf.widgets[0].sitekey);
  // Until the new secret runs, comments are refused, never let through.
  assert.match(await comment(), /code=comments\.check_failed/);
  await deploy();
  assert.equal(await comment(), "?comment=pending");
});

test("a stop on the way to another widget: the log says what was done, no key is left, comments are closed", async () => {
  cf.widgets = [];
  cf.failSecretPut = "TURNSTILE_SECRET";
  const count = () => w.query("SELECT count(*) AS n FROM system_log WHERE detail LIKE '%update.turnstile_widget%'")[0].n;
  const n = count();
  const half = await press({ replace: true });
  delete cf.failSecretPut;
  assert.deepEqual([half.status, half.json.error], [502, "update.cloudflare_error"], half.text);
  assert.equal(count(), n + 1);
  assert.deepEqual([siteKey(), await state(), await comment()], [null, "site_key", CLOSED]);
  // A site key goes into every page with a form: one Cloudflare would never make is not stored.
  cf.widgets[0].sitekey = `0x4AAA${"a".repeat(200)}`;
  const odd = await press();
  assert.equal(odd.status, 500, odd.text);
  assert.deepEqual([siteKey(), await state()], [null, "site_key"]);
  cf.widgets = [];
  assert.equal((await press()).status, 200);
  await deploy();
  assert.deepEqual([await state(), await comment()], ["ready", "?comment=pending"]);
});

test("the updater stays closed on such a blog, and no secret is in any answer or log", async () => {
  const start = await call("POST", "/update/run", { action: "start", version: "9.9.9" });
  assert.deepEqual([start.status, start.json.error], [409, "update.needs_deploy"], start.text);
  const rows = w.query("SELECT kind, detail FROM system_log");
  for (const action of ["update.turnstile_widget", "update.turnstile_secret", "setting.put"]) assert.ok(rows.some((r) => r.detail.includes(action)), action);
  const all = [...answers, ...logs, w.log(), JSON.stringify(rows), JSON.stringify(w.query("SELECT * FROM settings"))].join("\n");
  assert.ok(all.includes("update.handover"));
  assert.ok(!all.includes(CF_TOKEN), "the token");
  assert.ok(!all.includes("0x4AAAsecret"), "a widget's secret");
  assert.ok(!answers.some((a) => a.includes("sitekey") || cf.widgets.some((x) => a.includes(x.sitekey))), "the route answers no key");
});

test("the setup answer says whether `blog deploy` named this Worker, and only then", async () => {
  assert.equal((await setup()).deployed_by_cli, false);
  await deploy({ CF_ACCOUNT_ID: cf.account });
  assert.equal((await setup()).deployed_by_cli, false, "half a name is none");
  await deploy({ CF_ACCOUNT_ID: cf.account, CF_SCRIPT_NAME: cf.script });
  assert.equal((await setup()).deployed_by_cli, true);
});
