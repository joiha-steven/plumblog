// The media_clean token `blog media clean` mints for itself (docs/decisions/2026-12-06-clean-existing-media.md):
// the exact SQL crates/cli/src/token.rs sends (fixtures/media-clean-token.json, kept fresh by the CLI's
// test), replayed on the real Worker's D1. It reaches the five media-clean routes of an owner and
// nothing else: no read, no other owner route, not the anonymity switch, not /api/auth, not MCP tools
// outside the five. The admin cannot mint one. Revoked while anonymity mode is on, it is deleted.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";

import { d1Batch, startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const FIX = JSON.parse(readFileSync(new URL("./fixtures/media-clean-token.json", import.meta.url), "utf8"));
const SESSION = randomBytes(32).toString("base64url");
const OWNER_TOKEN = `plb_${randomBytes(32).toString("base64url")}`;

let w;
before(async () => {
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', '', 'owner', NULL, NULL, ${T}, ${T}),
        (2, 'wren', 'wren', 'Wren', '', 'writer', NULL, NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(SESSION)}', 1, ${T}, ${T + DAY});
      INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at) VALUES (1, 'owner-token', '${sha(OWNER_TOKEN)}', 'owner', ${T});`,
  });
});
after(async () => {
  await w?.stop();
});

const fill = (stmts, values) =>
  stmts.map((s) => ({ sql: s.sql, params: s.params.map((p) => p.replace(/\$(user|hash|now|expires|id)/g, (k) => values[k])) }));

/** What `blog media clean` mints for `user`: the token, its row id. */
function mint(user, { expires = T + 3_600_000 } = {}) {
  const token = `plb_${randomBytes(32).toString("base64url")}`;
  d1Batch(w.state, fill(FIX.create, { $user: String(user), $hash: sha(token), $now: String(T), $expires: String(expires) }));
  const row = w.query(`SELECT id, scope, expires_at FROM api_tokens WHERE token_hash = '${sha(token)}'`)[0];
  return { token, row };
}
const revoke = (id) => d1Batch(w.state, fill(FIX.revoke, { $id: String(id), $now: String(Date.now()) }));

const call = async (method, path, { token, body, session = false } = {}) => {
  const headers = {};
  if (token) headers.authorization = `Bearer ${token}`;
  if (session) {
    headers.cookie = `__Host-plumblog_session=${SESSION}`;
    headers.origin = w.url;
  }
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${w.url}${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  let json = null;
  try {
    json = text ? JSON.parse(text) : null;
  } catch {}
  return { status: res.status, json, text };
};
const setAnon = async (value) => assert.equal((await call("PUT", "/api/v1/settings/anonymity", { session: true, body: { value } })).status, 204);

test("the CLI's mint stores a media_clean token of the owner that expires in an hour", () => {
  const { row } = mint(1);
  assert.equal(row.scope, "media_clean");
  assert.equal(row.expires_at, T + 3_600_000);
});

test("a media_clean token gets the normal answers of the five media-clean routes", async () => {
  const { token } = mint(1);
  // Mode off: the routes' own refusal, past the access check.
  const off = await call("GET", "/api/v1/media/clean/status", { token });
  assert.equal(off.status, 409, off.text);
  assert.equal(off.json.error, "media.anonymity_off");
  await setAnon(true);
  try {
    const status = await call("GET", "/api/v1/media/clean/status", { token });
    assert.equal(status.status, 200, status.text);
    assert.deepEqual(Object.keys(status.json), ["left", "objects_left", "rows_per_batch", "trash_queued", "files_kept"]);
    const trash = await call("POST", "/api/v1/media/clean/trash", { token });
    assert.equal(trash.status, 200, trash.text);
    const discard = await call("POST", "/api/v1/media/clean/discard", { token, body: { keys: ["media-clean/AAAAAAAAAAAAAAAAAAAAAA/0123456789abcdef.webp"] } });
    assert.equal(discard.status, 200, discard.text);
    const stage = await call("POST", "/api/v1/media/999/clean/stage", { token, body: { part: "original" } });
    assert.equal(stage.status, 404, stage.text);
    const commit = await call("POST", "/api/v1/media/clean/commit", { token, body: { items: [] } });
    assert.equal(commit.status, 400, commit.text);
    assert.equal(commit.json.error, "input.invalid");
  } finally {
    await setAnon(false);
  }
});

test("a media_clean token is refused everywhere else: reads, owner routes, the anonymity switch, auth, MCP", async () => {
  const { token } = mint(1);
  await setAnon(true);
  try {
    for (const [method, path, body] of [
      ["GET", "/api/v1/posts"],
      ["GET", "/api/v1/media"],
      ["GET", "/api/v1/me"],
      ["GET", "/api/v1/settings"],
      ["GET", "/api/v1/media/usage"],
      ["DELETE", "/api/v1/media/1"],
      ["PUT", "/api/v1/settings/anonymity", { value: false }],
      ["PUT", "/api/v1/settings/site_title", { value: "x" }],
      ["POST", "/api/v1/posts", { title: "x", body: "x" }],
    ]) {
      const r = await call(method, path, { token, body });
      assert.equal(r.status, 403, `${method} ${path}: ${r.text}`);
      assert.equal(r.json.error, "auth.forbidden", `${method} ${path}`);
    }
    assert.equal(w.query("SELECT value_json FROM settings WHERE key = 'anonymity'")[0].value_json, "true", "the switch did not move");
    const auth = await call("GET", "/api/auth/tokens", { token });
    assert.equal(auth.status, 403, auth.text);
    // The same owner's owner token still reads: the refusals are the scope's, not the user's.
    assert.equal((await call("GET", "/api/v1/posts", { token: OWNER_TOKEN })).status, 200);
    const mcp = await fetch(`${w.url}/mcp`, {
      method: "POST",
      headers: { authorization: `Bearer ${token}`, "content-type": "application/json", accept: "application/json, text/event-stream" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" }),
    });
    const tools = (await mcp.json()).result.tools.map((t) => t.name).sort();
    assert.ok(tools.length === 5 && tools.every((n) => n.includes("clean")), JSON.stringify(tools));
  } finally {
    await setAnon(false);
  }
});

test("a writer's media_clean token, a revoked one and an expired one reach nothing", async () => {
  await setAnon(true);
  try {
    const writer = mint(2);
    // The mint lands only for the role it was capped against; the CLI mints for an owner only, but
    // a row written by hand must still be refused at use time.
    const handToken = `plb_${randomBytes(32).toString("base64url")}`;
    w.exec(`INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at) VALUES (2, 'hand', '${sha(handToken)}', 'media_clean', ${T})`);
    const hand = await call("GET", "/api/v1/media/clean/status", { token: handToken });
    assert.equal(hand.status, 403, hand.text);
    assert.equal(writer.row, undefined, "the CLI's mint writes no row for a writer");
    assert.equal((await call("GET", "/api/v1/media/clean/status", { token: writer.token })).status, 401);
    const expired = mint(1, { expires: T - 1 });
    assert.equal((await call("GET", "/api/v1/media/clean/status", { token: expired.token })).status, 401);
  } finally {
    await setAnon(false);
  }
  const live = mint(1);
  revoke(live.row.id);
  assert.equal((await call("GET", "/api/v1/media/clean/status", { token: live.token })).status, 401);
});

test("while anonymity mode is on, the CLI's revoke deletes the media_clean token row", async () => {
  await setAnon(true);
  try {
    const { token, row } = mint(1);
    assert.equal(w.query(`SELECT COUNT(*) AS n FROM api_tokens WHERE id = ${row.id}`)[0].n, 1);
    revoke(row.id);
    assert.equal(w.query(`SELECT COUNT(*) AS n FROM api_tokens WHERE id = ${row.id}`)[0].n, 0, "revoked while on: deleted");
    assert.equal((await call("GET", "/api/v1/media/clean/status", { token })).status, 401);
  } finally {
    await setAnon(false);
  }
});

test("the admin cannot mint a media_clean token", async () => {
  const before = w.query("SELECT COUNT(*) AS n FROM api_tokens")[0].n;
  const r = await call("POST", "/api/auth/tokens", { session: true, body: { name: "x", scope: "media_clean" } });
  assert.equal(r.status, 400, r.text);
  assert.equal(r.json.error, "input.invalid");
  assert.equal(w.query("SELECT COUNT(*) AS n FROM api_tokens")[0].n, before);
});
