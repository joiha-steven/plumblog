// Webhook create, list, enable/disable, delete and secret rotation over /api/v1 (issues #180,
// #210) on the real Worker and local D1: the secret is answered once and stored sealed, never
// listed or logged; URLs outside the send policy are refused; only the owner may manage them.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import * as gen from "../../web/admin/src/api/model.gen.ts";
import { checkShape } from "../shape-check.mjs";
import { d1Sql, startWorkers } from "./harness.mjs";

const { SHAPES, ...rest } = gen;
const lists = Object.fromEntries(Object.entries(rest).filter(([, v]) => Array.isArray(v)));
const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const plb = () => `plb_${randomBytes(32).toString("base64url")}`;
const TOK = { owner: plb(), ownerWriter: plb(), writer: plb(), read: plb() };
const WRITER_SESSION = randomBytes(32).toString("base64url");
const OWNER_SESSION = randomBytes(32).toString("base64url");
const seedSql = [
  "INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES " +
    `(1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}), (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T});`,
  "INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES " +
    `(1, 'owner', '${sha(TOK.owner)}', 'owner', ${T}, NULL, NULL), (1, 'owner-writer', '${sha(TOK.ownerWriter)}', 'writer', ${T}, NULL, NULL), ` +
    `(2, 'writer', '${sha(TOK.writer)}', 'writer', ${T}, NULL, NULL), (1, 'reader', '${sha(TOK.read)}', 'read', ${T}, NULL, NULL);`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(WRITER_SESSION)}', 2, ${T}, ${T + 86_400_000}), ('${sha(OWNER_SESSION)}', 1, ${T}, ${T + 86_400_000});`,
].join("\n");

let w, noKey;
before(async () => {
  // One at a time (harness.mjs startWorkers): concurrent cold starts on CI miss the ready window, as limit-key.test.mjs found.
  [w, noKey] = await startWorkers([{ seedSql }, { seedSql, vars: { WEBHOOK_KEY: "not-a-key" } }]);
});
after(async () => {
  await Promise.all([w?.stop(), noKey?.stop()]);
});

const sql = (command, on = w) => d1Sql(on.state, command);
async function api(method, path, { token = TOK.owner, session, origin, body, on = w } = {}) {
  const headers = {};
  if (session) {
    headers.cookie = `__Host-plumblog_session=${session}`;
    // `origin: null` sends none; a string sends that one (CSRF tests); absent, the site's own.
    if (origin !== null) headers.origin = origin ?? on.url;
  }
  else if (token) headers.authorization = `Bearer ${token}`;
  else headers.origin = on.url; // anonymous, as a browser sends it
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${on.url}/api/v1${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
/** The entries whose subject (the first line of `detail`) is webhook `id`. */
const subject = (id) => `detail LIKE 'webhook ${id}' || char(10) || '%'`;
const URL_WITH_TOKEN = "https://hooks.example.com/in?token=receiver-private-token";

test("create answers the whsec_ secret once; list never shows it; the row holds it sealed", async () => {
  const made = await api("POST", "/webhooks", { body: { url: URL_WITH_TOKEN, events: ["post.deleted", "post.published"] } });
  assert.equal(made.status, 201, made.text);
  assert.deepEqual(checkShape(SHAPES, lists, "webhook_created", made.json), []);
  assert.match(made.json.secret, /^whsec_[A-Za-z0-9+/]{43}=$/);
  assert.deepEqual(made.json.events, ["post.published", "post.deleted"]);
  assert.equal(made.json.enabled, true);
  assert.equal(made.json.url, URL_WITH_TOKEN);

  const [row] = sql(`SELECT secret, events FROM webhooks WHERE id = ${made.json.id}`);
  assert.match(row.secret, /^v1:/, "stored sealed");
  assert.ok(!row.secret.includes(made.json.secret.slice(6)));
  assert.equal(row.events, "post.published,post.deleted");

  const list = await api("GET", "/webhooks");
  assert.equal(list.status, 200);
  assert.deepEqual(checkShape(SHAPES, lists, "webhook_list", list.json), []);
  assert.ok(list.json.webhooks.some((h) => h.id === made.json.id));
  assert.ok(!list.text.includes("secret") && !list.text.includes("whsec_") && !list.text.includes("v1:"), list.text);

  const log = sql(`SELECT kind, detail FROM system_log WHERE ${subject(made.json.id)}`);
  console.log("create log:", JSON.stringify(log));
  assert.equal(log.length, 1);
  assert.equal(log[0].kind, "settings.changed");
  assert.match(log[0].detail, /action\twebhook\.create/);
  assert.match(log[0].detail, /host\thooks\.example\.com/);
  const all = JSON.stringify(sql("SELECT * FROM system_log"));
  assert.ok(!all.includes(made.json.secret.slice(6)) && !all.includes("receiver-private-token"), "no secret or URL token in the log");
});

test("the list carries each webhook's newest delivery, by state, and never its payload", async () => {
  const made = (await api("POST", "/webhooks", { body: { url: "https://hooks.example.com/last", events: ["post.published"] } })).json;
  const last = async () => {
    const list = await api("GET", "/webhooks");
    assert.deepEqual(checkShape(SHAPES, lists, "webhook_list", list.json), []);
    assert.ok(!list.text.includes("payload") && !list.text.includes("SECRET-PAYLOAD"), list.text);
    return list.json.webhooks.find((h) => h.id === made.id).last_delivery;
  };
  assert.equal(await last(), null, "a new webhook has none");
  const add = (msg, at, attempts, next, status, error) =>
    sql(
      `INSERT INTO webhook_deliveries (webhook_id, msg_id, event, payload, attempts, next_at_ms, last_status, last_error, created_at_ms) VALUES (${made.id}, '${msg}', 'post.updated', '{"x":"SECRET-PAYLOAD"}', ${attempts}, ${next}, ${status}, ${error}, ${at})`,
    );
  add("old", 100, 1, "NULL", 204, "NULL");
  const state = async (want) => assert.deepEqual(await last(), want);
  await state({ event: "post.updated", created_at: 100, state: "delivered", attempts: 1, status: 204, error: null });
  add("w", 200, 0, 200, "NULL", "NULL");
  await state({ event: "post.updated", created_at: 200, state: "waiting", attempts: 0, status: null, error: null });
  sql(`UPDATE webhook_deliveries SET attempts = 2, next_at_ms = 900, last_status = 503, last_error = 'status' WHERE msg_id = 'w'`);
  await state({ event: "post.updated", created_at: 200, state: "retrying", attempts: 2, status: 503, error: "status" });
  sql(`UPDATE webhook_deliveries SET attempts = 5, next_at_ms = NULL, last_status = NULL, last_error = 'timeout' WHERE msg_id = 'w'`);
  await state({ event: "post.updated", created_at: 200, state: "failed", attempts: 5, status: null, error: "timeout" });
  // Not deleted: SQLite reuses the id, and a later test reads the log by webhook id.
});

test("URLs outside the send policy and bad events are refused; nothing is saved", async () => {
  const before = sql("SELECT count(*) AS n FROM webhooks")[0].n;
  for (const url of ["http://hooks.example.com/in", "https://10.0.0.1/in", "https://192.168.1.10/in", "https://localhost/in", "https://[::1]/in", "https://u:p@hooks.example.com/", "https://intranet/in"]) {
    const r = await api("POST", "/webhooks", { body: { url, events: ["post.published"] } });
    assert.deepEqual([r.status, r.json.error, r.json.field], [400, "webhook.url_blocked", "url"], url);
  }
  for (const events of [[], ["post.nope"], "post.published", [1], ["post.published", 2]]) {
    const r = await api("POST", "/webhooks", { body: { url: "https://hooks.example.com/x", events } });
    assert.deepEqual([r.status, r.json.error, r.json.field], [400, "input.invalid", "events"], JSON.stringify(events));
  }
  assert.equal(sql("SELECT count(*) AS n FROM webhooks")[0].n, before);
});

test("disable, enable and delete; unknown ids are 404", async () => {
  const made = (await api("POST", "/webhooks", { body: { url: "https://hooks.example.com/toggle", events: ["post.updated"] } })).json;
  const off = await api("PATCH", `/webhooks/${made.id}`, { body: { enabled: false } });
  assert.equal(off.status, 200);
  assert.deepEqual(checkShape(SHAPES, lists, "webhook", off.json), []);
  assert.equal(off.json.enabled, false);
  assert.equal(sql(`SELECT enabled FROM webhooks WHERE id = ${made.id}`)[0].enabled, 0);
  const [sealed] = sql(`SELECT secret FROM webhooks WHERE id = ${made.id}`);
  assert.equal((await api("PATCH", `/webhooks/${made.id}`, { body: { enabled: true } })).json.enabled, true);
  assert.deepEqual(sql(`SELECT secret FROM webhooks WHERE id = ${made.id}`)[0], sealed, "toggling keeps the secret");

  assert.equal((await api("DELETE", `/webhooks/${made.id}`)).status, 204);
  assert.equal(sql(`SELECT count(*) AS n FROM webhooks WHERE id = ${made.id}`)[0].n, 0);
  assert.ok(!(await api("GET", "/webhooks")).json.webhooks.some((h) => h.id === made.id));
  const actions = sql(`SELECT detail FROM system_log WHERE ${subject(made.id)} ORDER BY id`).map((r) => r.detail.match(/action\t(\S+)/)[1]);
  assert.deepEqual(actions, ["webhook.create", "webhook.disable", "webhook.enable", "webhook.delete"]);

  for (const [method, body] of [["DELETE"], ["PATCH", { enabled: false }]]) {
    const r = await api(method, `/webhooks/${made.id}`, { body });
    assert.deepEqual([r.status, r.json.error], [404, "store.not_found"], method);
  }
});

test("only the owner manages webhooks: writer, owner's writer-scope token and read token get 403", async () => {
  const before = sql("SELECT count(*) AS n FROM webhooks")[0].n;
  const id = (await api("GET", "/webhooks")).json.webhooks[0].id;
  for (const token of [TOK.writer, TOK.ownerWriter, TOK.read]) {
    for (const [method, path, body] of [
      ["GET", "/webhooks"],
      ["POST", "/webhooks", { url: "https://hooks.example.com/w", events: ["post.published"] }],
      ["PATCH", `/webhooks/${id}`, { enabled: false }],
      ["DELETE", `/webhooks/${id}`],
    ]) {
      const r = await api(method, path, { token, body });
      assert.deepEqual([r.status, r.json.error], [403, "auth.forbidden"], `${method} ${path}`);
    }
  }
  assert.equal(sql("SELECT count(*) AS n FROM webhooks")[0].n, before);
  assert.equal(sql(`SELECT enabled FROM webhooks WHERE id = ${id}`)[0].enabled, 1);
});

test("a bad WEBHOOK_KEY: 503 webhook.key_invalid, logged, nothing saved", async () => {
  const r = await api("POST", "/webhooks", { on: noKey, body: { url: "https://hooks.example.com/k", events: ["post.published"] } });
  assert.deepEqual([r.status, r.json.error], [503, "webhook.key_invalid"]);
  assert.equal(sql("SELECT count(*) AS n FROM webhooks", noKey)[0].n, 0);
  const log = sql("SELECT kind, error_code, detail FROM system_log WHERE kind = 'error'", noKey);
  console.log("key log:", JSON.stringify(log));
  assert.equal(log.length, 1);
  assert.equal(log[0].error_code, "webhook.key_invalid");
  assert.match(log[0].detail, /^webhook\.create\n/);
});

test("rotate: a new whsec_ secret once, stored sealed, only the secret changes, logged without it", async () => {
  // SQLite reuses a deleted id: read only the entries written from here on.
  const from = sql("SELECT coalesce(max(id), 0) AS n FROM system_log")[0].n;
  const made = (await api("POST", "/webhooks", { body: { url: URL_WITH_TOKEN, events: ["post.published"] } })).json;
  assert.equal((await api("PATCH", `/webhooks/${made.id}`, { body: { enabled: false } })).status, 200);
  const [old] = sql(`SELECT url, events, secret, enabled, created_at FROM webhooks WHERE id = ${made.id}`);
  const r = await api("POST", `/webhooks/${made.id}/secret`);
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(checkShape(SHAPES, lists, "webhook_created", r.json), []);
  assert.match(r.json.secret, /^whsec_[A-Za-z0-9+/]{43}=$/);
  assert.notEqual(r.json.secret, made.secret);
  assert.deepEqual(r.json, { ...made, enabled: false, secret: r.json.secret }, "the row as written, enabled kept");
  const [now] = sql(`SELECT url, events, secret, enabled, created_at FROM webhooks WHERE id = ${made.id}`);
  assert.match(now.secret, /^v1:/, "stored sealed");
  assert.notEqual(now.secret, old.secret);
  assert.ok(!now.secret.includes(r.json.secret.slice(6)));
  assert.deepEqual({ ...now, secret: "" }, { ...old, secret: "" }, "only the secret changed");

  const again = await api("POST", `/webhooks/${made.id}/secret`);
  assert.notEqual(again.json.secret, r.json.secret, "each rotation is a new secret");
  const list = await api("GET", "/webhooks");
  assert.ok(!list.text.includes("whsec_") && !list.text.includes("v1:"), "never listed");

  const actions = sql(`SELECT kind, detail FROM system_log WHERE id > ${from} AND ${subject(made.id)} ORDER BY id`);
  console.log("rotate log:", JSON.stringify(actions.slice(-1)));
  assert.deepEqual(
    actions.map((a) => [a.kind, a.detail.match(/action\t(\S+)/)[1]]),
    [["settings.changed", "webhook.create"], ["settings.changed", "webhook.disable"], ["settings.changed", "webhook.secret_rotated"], ["settings.changed", "webhook.secret_rotated"]],
  );
  const all = JSON.stringify(sql("SELECT * FROM system_log"));
  for (const s of [made.secret, r.json.secret, again.json.secret]) assert.ok(!all.includes(s.slice(6)), "no secret in the log");
  assert.ok(!all.includes("receiver-private-token"));
});

test("rotate: unknown id 404 and nothing logged; writer session and writer/read tokens 403; anonymous 401", async () => {
  const id = (await api("POST", "/webhooks", { body: { url: "https://hooks.example.com/rot", events: ["post.published"] } })).json.id;
  const sealed = () => sql(`SELECT secret FROM webhooks WHERE id = ${id}`)[0].secret;
  const before = sealed();
  const logs = () => sql("SELECT count(*) AS n FROM system_log")[0].n;
  const n = logs();
  const gone = await api("POST", "/webhooks/999999/secret");
  assert.deepEqual([gone.status, gone.json.error], [404, "store.not_found"]);
  assert.equal(logs(), n, "a 404 logs nothing");
  for (const [who, opts] of [["writer session", { session: WRITER_SESSION }], ["writer token", { token: TOK.writer }], ["owner writer-scope token", { token: TOK.ownerWriter }], ["read token", { token: TOK.read }]]) {
    const r = await api("POST", `/webhooks/${id}/secret`, opts);
    assert.deepEqual([r.status, r.json.error], [403, "auth.forbidden"], who);
    assert.ok(!r.text.includes("whsec_"), who);
  }
  const anon = await api("POST", `/webhooks/${id}/secret`, { token: null });
  assert.deepEqual([anon.status, anon.json.error], [401, "auth.unauthenticated"]);
  assert.equal(sealed(), before, "nothing changed");
});

test("rotate CSRF: an owner session with no Origin or a foreign one is refused and nothing changes", async () => {
  const id = (await api("POST", "/webhooks", { body: { url: "https://hooks.example.com/csrf", events: ["post.published"] } })).json.id;
  const sealed = () => sql(`SELECT secret FROM webhooks WHERE id = ${id}`)[0].secret;
  const before = sealed();
  for (const origin of [null, "http://evil.example", "null", w.url.replace("127.0.0.1", "localhost")]) {
    const r = await api("POST", `/webhooks/${id}/secret`, { session: OWNER_SESSION, origin });
    assert.deepEqual([r.status, r.json.error], [403, "auth.forbidden"], `origin ${origin}`);
    assert.ok(!r.text.includes("whsec_"), `origin ${origin}`);
  }
  assert.equal(sealed(), before, "nothing changed");
  // The same session from the site's own origin works, so the refusals above were the Origin check.
  const ok = await api("POST", `/webhooks/${id}/secret`, { session: OWNER_SESSION });
  assert.equal(ok.status, 200);
  assert.match(ok.json.secret, /^whsec_/);
});

test("rotate with a bad WEBHOOK_KEY: 503 webhook.key_invalid, logged, the secret unchanged", async () => {
  sql(`INSERT INTO webhooks (url, events, secret, enabled, created_at) VALUES ('https://hooks.example.com/nk', 'post.published', 'v1:kept', 1, ${T})`, noKey);
  const [{ id }] = sql("SELECT id FROM webhooks WHERE url = 'https://hooks.example.com/nk'", noKey);
  const r = await api("POST", `/webhooks/${id}/secret`, { on: noKey });
  assert.deepEqual([r.status, r.json.error], [503, "webhook.key_invalid"]);
  assert.equal(sql(`SELECT secret FROM webhooks WHERE id = ${id}`, noKey)[0].secret, "v1:kept");
  const log = sql("SELECT error_code, detail FROM system_log WHERE kind = 'error' AND detail LIKE 'webhook.rotate_secret%'", noKey);
  console.log("rotate key log:", JSON.stringify(log));
  assert.equal(log.length, 1);
  assert.equal(log[0].error_code, "webhook.key_invalid");
});

test("at most 15 webhooks: one more is 409 webhook.limit_reached, nothing saved; a delete makes room", async () => {
  const MAX = 15; // plumblog_store::MAX_WEBHOOKS
  const have = () => sql("SELECT count(*) AS n FROM webhooks")[0].n;
  const make = (i) => api("POST", "/webhooks", { body: { url: `https://hooks.example.com/cap/${i}`, events: ["post.published"] } });
  for (let i = have(); i < MAX - 1; i++) assert.equal((await make(i)).status, 201);
  // Two at once for the last place: the count and the insert are one statement, so one wins.
  const race = await Promise.all([make("race-a"), make("race-b")]);
  console.log("race for the last place:", race.map((r) => r.status));
  assert.deepEqual(race.map((r) => r.status).sort(), [201, 409]);
  assert.equal(have(), MAX);
  const over = await make("over");
  console.log("over the cap:", over.status, over.text);
  assert.deepEqual([over.status, over.json.error], [409, "webhook.limit_reached"]);
  assert.ok(!over.text.includes("whsec_"));
  // Only the Worker console logs this refusal, not the system log: the owner fixes it by deleting one, unlike a bad WEBHOOK_KEY.
  assert.equal(sql("SELECT count(*) AS n FROM system_log WHERE kind = 'error'")[0].n, 0);
  assert.equal(have(), MAX);
  const id = (await api("GET", "/webhooks")).json.webhooks.at(-1).id;
  assert.equal((await api("DELETE", `/webhooks/${id}`)).status, 204);
  assert.equal((await make("after")).status, 201);
  assert.equal(have(), MAX);
});
