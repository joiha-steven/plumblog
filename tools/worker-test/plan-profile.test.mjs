// The Cloudflare plan setting (plumblog_model::plan): who may write it, that a site detected as
// free cannot be set to paid, that only the CLI writes the detected value, and that the upload
// body cap follows the plan. Real Worker over HTTP with local D1 and R2.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, describe, test } from "node:test";

import { startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const MIB = 1024 * 1024;
const sha = (s) => createHash("sha256").update(s).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const SESSION = randomBytes(32).toString("base64url");
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const OWNER = { cookie: SESSION };
const BEARER = { bearer: TOKEN };

async function api(w, method, path, { body, raw, as = {} } = {}) {
  const h = { origin: w.url };
  if (as.cookie) h.cookie = `${COOKIE}=${as.cookie}`;
  if (as.bearer) h.authorization = `Bearer ${as.bearer}`;
  let payload = raw;
  if (body !== undefined) {
    h["content-type"] = "application/json";
    payload = JSON.stringify(body);
  }
  const res = await fetch(w.url + path, { method, headers: h, body: payload });
  const text = await res.text();
  return { status: res.status, text, json: text ? JSON.parse(text) : null };
}

const seed = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at)
    VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha(SESSION))}, 1, ${T}, ${T + 29 * DAY});`,
  `INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at)
    VALUES (11, 1, 'boss', ${sq(sha(TOKEN))}, 'owner', ${T}, NULL, NULL);`,
].join("\n");

const upload = (w, bytes) =>
  api(w, "POST", `/api/v1/media?${new URLSearchParams({ name: "a.png", mime: "image/png", width: 1, height: 1 })}`, {
    as: OWNER,
    raw: bytes,
  });

describe("plan profile", () => {
  let w;
  before(async () => {
    w = await startWorker({ seedSql: seed });
  });
  after(async () => {
    await w?.stop();
  });
  const stored = (k) => w.query(`SELECT value_json FROM settings WHERE key = ${sq(k)}`)[0]?.value_json;
  const put = (key, value, as = OWNER) => api(w, "PUT", `/api/v1/settings/${key}`, { as, body: { value } });

  test("a token cannot move the plan; the owner's session can, and only to a plan word", async () => {
    assert.equal((await put("cloudflare_plan", "paid", BEARER)).status, 403);
    assert.equal((await put("cloudflare_plan", "gold")).status, 400);
    assert.equal((await put("cloudflare_plan", true)).status, 400);
    assert.equal(stored("cloudflare_plan"), undefined);
  });

  test("only the CLI writes what Cloudflare said", async () => {
    const r = await put("cloudflare_plan_detected", "paid");
    assert.equal(r.status, 400);
    assert.equal(stored("cloudflare_plan_detected"), undefined);
  });

  test("the upload cap is the free plan's until the plan is paid", async () => {
    const big = Buffer.alloc(21 * MIB);
    assert.equal((await upload(w, big)).json.error, "api.body_too_large");
    assert.equal((await put("cloudflare_plan", "paid")).status, 204);
    assert.equal(stored("cloudflare_plan"), '"paid"');
    const paid = await upload(w, big);
    assert.notEqual(paid.json?.error, "api.body_too_large", paid.text);
    assert.equal((await upload(w, Buffer.alloc(51 * MIB))).json.error, "api.body_too_large");
    assert.equal((await put("cloudflare_plan", "free")).status, 204);
    assert.equal((await upload(w, big)).json.error, "api.body_too_large");
  });

  test("an account detected as free cannot be set to paid", async () => {
    w.exec(`INSERT INTO settings (key, value_json, updated_at) VALUES ('cloudflare_plan_detected', '"free"', ${T})`);
    const r = await put("cloudflare_plan", "paid");
    assert.equal(r.status, 400);
    assert.equal(r.json.field, "value");
    assert.equal(stored("cloudflare_plan"), '"free"');
    assert.equal((await put("cloudflare_plan", "free")).status, 204);
  });

  test("the write budget default follows the plan", async () => {
    const r = await api(w, "GET", "/api/v1/reference", { as: BEARER });
    const s = r.json.settings?.find((x) => x.key === "write_daily_rows");
    assert.ok(s, r.text);
    // The reference states the free default; a paid site's is larger (model tests hold the numbers).
    assert.equal(s.default, 25_000);
  });
});
