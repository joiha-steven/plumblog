// D1's Free-plan daily row limit (issue #252): a test build fakes the refusal with
// `x-test-d1-daily-limit: read|write` (D1's documented text, through the real classifier), so
// the API and MCP answer 503 `store.daily_limit` with `Retry-After` and `resets_at`, and a
// refused write changes nothing. The real error text is not observed yet (see the
// throwaway-site skill, drill list).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, describe, test } from "node:test";

import { startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const b64u = (buf) => Buffer.from(buf).toString("base64url");
const SESSION = b64u(randomBytes(32));
const TOKEN = `plb_${b64u(randomBytes(32))}`;
let w;

before(async () => {
  w = await startWorker();
  w.exec(`INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (101, 'dl-olga', 'dl-olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
    INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha256hex(SESSION)}', 101, ${T}, ${T + DAY});
    INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
      (21, 101, 'dl-bot', '${sha256hex(TOKEN)}', 'owner', ${T}, NULL, NULL);`);
});
after(async () => {
  await w?.stop();
});

async function api(method, path, { body, fake } = {}) {
  const headers = { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}` };
  if (fake) headers["x-test-d1-daily-limit"] = fake;
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(w.url + path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, headers: res.headers, json: text.startsWith("{") ? JSON.parse(text) : null };
}

/** The reset must be the next 00:00 UTC after the answer, and Retry-After the seconds to it. */
function assertReset(r, before, after) {
  assert.equal(r.json.error, "store.daily_limit");
  const midnight = (ms) => (Math.floor(ms / DAY) + 1) * DAY;
  assert.ok([midnight(before), midnight(after)].includes(r.json.resets_at), `resets_at ${r.json.resets_at}`);
  const wait = Number(r.headers.get("retry-after"));
  assert.ok(Number.isInteger(wait) && wait > 0 && wait <= 86_400, `Retry-After ${wait}`);
  assert.ok(Math.abs(wait * 1000 - (r.json.resets_at - Date.now())) <= 3000, "Retry-After matches resets_at");
}

describe("D1 daily limit", () => {
  test("a refused write is 503 store.daily_limit, changes nothing, and is logged with the request id", async () => {
    const made = await api("POST", "/api/v1/tags", { body: { slug: "keep", name: "Keep" } });
    assert.equal(made.status, 201, JSON.stringify(made.json));
    const tags = () => JSON.stringify(w.query("SELECT * FROM tags ORDER BY id"));
    const before = tags();
    const t0 = Date.now();
    const r = await api("PATCH", `/api/v1/tags/${made.json.id}`, { body: { name: "Changed" }, fake: "write" });
    assert.equal(r.status, 503);
    assertReset(r, t0, Date.now());
    assert.equal(tags(), before);
    for (let i = 0; i < 50 && !/PATCH \/api\/v1\/tags\/\d+ -> 503/.test(w.log()); i++) await new Promise((r) => setTimeout(r, 100));
    assert.match(w.log(), /\[[\w-]+\] PATCH \/api\/v1\/tags\/\d+ -> 503 store\.daily_limit/);
    const again = await api("PATCH", `/api/v1/tags/${made.json.id}`, { body: { name: "Changed" } });
    assert.equal(again.status, 200, "without the fake the same write works");
  });

  test("a read refused is 503 store.daily_limit too, and a write-only limit still reads", async () => {
    const t0 = Date.now();
    const r = await api("GET", "/api/v1/tags", { fake: "read" });
    assert.equal(r.status, 503);
    assertReset(r, t0, Date.now());
    const ok = await api("GET", "/api/v1/tags", { fake: "write" });
    assert.equal(ok.status, 200);
  });

  test("an MCP tool call gets the same code and resets_at", async () => {
    const tagId = w.query("SELECT id FROM tags WHERE slug = 'keep'")[0].id;
    const t0 = Date.now();
    const res = await fetch(`${w.url}/mcp`, {
      method: "POST",
      headers: { authorization: `Bearer ${TOKEN}`, "content-type": "application/json", accept: "application/json, text/event-stream", "x-test-d1-daily-limit": "write" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "tag_update", arguments: { id: tagId, name: "Via MCP" } } }),
    });
    const out = await res.json();
    assert.equal(out.result.isError, true, JSON.stringify(out));
    assert.equal(out.result.structuredContent.error, "store.daily_limit");
    const at = out.result.structuredContent.resets_at;
    assert.ok([(Math.floor(t0 / DAY) + 1) * DAY, (Math.floor(Date.now() / DAY) + 1) * DAY].includes(at), `resets_at ${at}`);
    assert.equal(w.query(`SELECT name FROM tags WHERE id = ${tagId}`)[0].name, "Changed");
  });

  test("a request without the header never sees the fake", async () => {
    assert.equal((await api("GET", "/api/v1/tags")).status, 200);
  });
});
