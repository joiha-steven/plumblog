// GET /api/v1/media/usage (docs/ARCHITECTURE.md, Daily upload cap) on the real Worker: who may
// read it, that it follows uploads and the cap setting, and that the cap refusal carries the
// same numbers. Access is `media.upload`, so a read token is refused.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, describe, test } from "node:test";

import { seedSample, startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const COOKIE = "__Host-plumblog_session";
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const b64u = (buf) => Buffer.from(buf).toString("base64url");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const newSecret = () => `plb_${b64u(randomBytes(32))}`;
const GIB = 2 ** 30;

function jpeg(w, h) {
  const sof = Buffer.from([0xff, 0xc0, 0, 11, 8, h >> 8, h & 255, w >> 8, w & 255, 1, 1, 0x11, 0]);
  const app0 = Buffer.from([0xff, 0xe0, 0, 16, 0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]);
  return Buffer.concat([Buffer.from([0xff, 0xd8]), app0, sof, Buffer.from([0xff, 0xd9])]);
}
const size = jpeg(10, 10).length;

const TOK = { owner: newSecret(), writer: newSecret(), read: newSecret() };
const OWNER = b64u(randomBytes(32));
const WRITER = b64u(randomBytes(32));
let w;

before(async () => {
  w = await startWorker();
  await seedSample(w);
  w.exec(
    [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (101, 'mu-olga', 'mu-olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}),
        (102, 'mu-will', 'mu-will', 'Will', 'writer', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha256hex(OWNER))}, 101, ${T}, ${T + DAY}),
        (${sq(sha256hex(WRITER))}, 102, ${T}, ${T + DAY});`,
      `INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
        (31, 101, 'owner-bot', ${sq(sha256hex(TOK.owner))}, 'owner', ${T}, NULL, NULL),
        (32, 102, 'writer-bot', ${sq(sha256hex(TOK.writer))}, 'writer', ${T}, NULL, NULL),
        (33, 102, 'read-bot', ${sq(sha256hex(TOK.read))}, 'read', ${T}, NULL, NULL);`,
    ].join("\n"),
  );
});
after(async () => {
  await w?.stop();
});

/** A session write must come from the site's own origin, which the sample sets. */
const siteOrigin = () => {
  const row = w.query("SELECT value_json FROM settings WHERE key = 'origin'")[0];
  return row ? JSON.parse(row.value_json) : w.url;
};

async function api(method, path, { bearer, cookie, body, raw } = {}) {
  const h = { origin: siteOrigin() };
  if (bearer) h.authorization = `Bearer ${bearer}`;
  if (cookie) h.cookie = `${COOKIE}=${cookie}`;
  let payload = raw;
  if (body !== undefined) {
    h["content-type"] = "application/json";
    payload = JSON.stringify(body);
  }
  const res = await fetch(w.url + path, { method, headers: h, body: payload });
  const text = await res.text();
  return { status: res.status, text, json: text.startsWith("{") ? JSON.parse(text) : null };
}
const upload = (name) =>
  api("POST", `/api/v1/media?${new URLSearchParams({ name, mime: "image/jpeg", width: 10, height: 10 })}`, { bearer: TOK.writer, raw: jpeg(10, 10) });
const usage = (as) => api("GET", "/api/v1/media/usage", as);
const today = () => Math.floor(Date.now() / DAY);

describe("GET /api/v1/media/usage", () => {
  test("owner and writer sessions and tokens read it; a read token and anonymous do not", async () => {
    for (const [who, as] of [["owner session", { cookie: OWNER }], ["writer session", { cookie: WRITER }], ["owner token", { bearer: TOK.owner }], ["writer token", { bearer: TOK.writer }]]) {
      const r = await usage(as);
      assert.equal(r.status, 200, `${who}: ${r.text}`);
    }
    assert.equal((await usage({ bearer: TOK.read })).status, 403, "media.upload is not in a read token");
    assert.equal((await usage({})).status, 401);
  });

  test("it starts at zero with the default cap and resets at the next 00:00 UTC", async () => {
    const day = today();
    const r = await usage({ cookie: WRITER });
    // The largest file in parts and its part size ride along (decision 2026-12-07-chunked-upload).
    assert.deepEqual(r.json, { used_bytes: 0, limit_bytes: 2 * GIB, left_bytes: 2 * GIB, resets_at: (day + 1) * DAY, file_max_bytes: 500 * 2 ** 20, part_bytes: 10 * 2 ** 20 });
  });

  test("used_bytes grows with an upload", async () => {
    const before = (await usage({ cookie: WRITER })).json.used_bytes;
    assert.equal((await upload("one.jpg")).status, 201);
    const after = (await usage({ cookie: WRITER })).json;
    assert.equal(after.used_bytes, before + size);
    assert.equal(after.left_bytes, after.limit_bytes - after.used_bytes);
  });

  test("the cap setting (owner session) shows in the usage; deleting it brings the default back", async () => {
    const put = (as, value) => api("PUT", "/api/v1/settings/upload_daily_bytes", { ...as, body: { value } });
    assert.equal((await put({ cookie: OWNER }, 5 * GIB)).status, 204);
    assert.equal((await usage({ cookie: WRITER })).json.limit_bytes, 5 * GIB);
    // Session only: neither a writer's session nor an owner's token changes it.
    assert.equal((await put({ cookie: WRITER }, 1)).status, 403);
    assert.equal((await put({ bearer: TOK.owner }, 1)).status, 403);
    assert.equal((await usage({ cookie: WRITER })).json.limit_bytes, 5 * GIB);
    assert.equal((await api("DELETE", "/api/v1/settings/upload_daily_bytes", { cookie: OWNER })).status, 204);
    assert.equal((await usage({ cookie: WRITER })).json.limit_bytes, 2 * GIB);
  });

  test("lowered under what is used: left is 0, never negative", async () => {
    const used = (await usage({ cookie: WRITER })).json.used_bytes;
    assert.ok(used > 1);
    assert.equal((await api("PUT", "/api/v1/settings/upload_daily_bytes", { cookie: OWNER, body: { value: 1 } })).status, 204);
    const r = (await usage({ cookie: WRITER })).json;
    assert.deepEqual([r.limit_bytes, r.left_bytes, r.used_bytes], [1, 0, used]);
    assert.equal((await api("DELETE", "/api/v1/settings/upload_daily_bytes", { cookie: OWNER })).status, 204);
  });

  test("a cap reached mid-batch: the next upload is 429 media.daily_quota with the usage's numbers", async () => {
    const cap = 2 * size + 1;
    assert.equal((await api("PUT", "/api/v1/settings/upload_daily_bytes", { cookie: OWNER, body: { value: cap } })).status, 204);
    w.exec(`INSERT OR REPLACE INTO upload_usage (day, bytes) VALUES (${today()}, 0)`);
    assert.equal((await upload("a.jpg")).status, 201);
    assert.equal((await upload("b.jpg")).status, 201);
    const over = await upload("c.jpg");
    assert.equal(over.status, 429, over.text);
    const u = (await usage({ cookie: WRITER })).json;
    assert.deepEqual(over.json, { error: "media.daily_quota", limit_bytes: u.limit_bytes, left_bytes: u.left_bytes, resets_at: u.resets_at });
    assert.equal(u.left_bytes, 1);
    assert.equal(u.used_bytes, 2 * size);
  });

  test("the MCP tool media_usage is listed read-only and answers", async () => {
    const rpc = (method, params) =>
      fetch(`${w.url}/mcp`, {
        method: "POST",
        headers: { authorization: `Bearer ${TOK.writer}`, "content-type": "application/json", accept: "application/json, text/event-stream" },
        body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
      }).then((r) => r.json());
    const tool = (await rpc("tools/list")).result.tools.find((t) => t.name === "media_usage");
    assert.ok(tool, "listed");
    assert.equal(tool.annotations?.readOnlyHint, true);
    const out = await rpc("tools/call", { name: "media_usage", arguments: {} });
    assert.match(JSON.stringify(out), /limit_bytes/);
  });
});
