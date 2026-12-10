// A `from` ending in `/*` saved before folder redirects (v0.1.1, or the previous Worker during an
// update window) is one plain row in `redirects`, `from_path = '/old-folder/*'` (#690, shown by
// upgrade-window.test.mjs). Today's API reads such a `from` as a folder rule, so DELETE and an
// edit (`replaces`) must also take that plain row away, or the owner can never remove it.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");
// As v0.1.1 stores them: plain rows whose path ends in /*.
const LITERAL = ["/old-folder/*", "/older/*", "/oldest/*"];

let worker;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T});
      ${LITERAL.map((p) => `INSERT INTO redirects (from_path, to_path, created_at) VALUES ('${p}', '/tag/*', ${T});`).join("\n")}`,
  });
});
after(async () => {
  await worker?.stop();
});

async function api(method, path, body) {
  const res = await fetch(`${worker.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  return { status: res.status, raw };
}
const plainRow = (from) => worker.query(`SELECT from_path FROM redirects WHERE from_path = '${from}'`).length;
const reader = (path) => fetch(`${worker.url}${path}`, { redirect: "manual" });

test("the seeded rows redirect the literal path, as on v0.1.1", async () => {
  for (const from of LITERAL) {
    assert.equal(plainRow(from), 1, from);
    assert.equal((await reader(from)).status, 301, from);
  }
});

test("DELETE of a folder-shaped from also removes the plain row", async () => {
  const r = await api("DELETE", `/redirects?from=${encodeURIComponent("/old-folder/*")}`);
  assert.equal(r.status, 204, r.raw);
  assert.equal(plainRow("/old-folder/*"), 0, "the plain row is gone");
  assert.notEqual((await reader("/old-folder/*")).status, 301, "the reader no longer redirects");
});

test("an edit into a folder rule replaces the plain row", async () => {
  const r = await api("PUT", "/redirects", { from: "/older/*", to: "/tag/*", replaces: "/older/*" });
  assert.equal(r.status, 204, r.raw);
  assert.equal(plainRow("/older/*"), 0, "the plain row is gone");
  assert.deepEqual(worker.query("SELECT from_prefix, to_path FROM redirect_prefixes"), [{ from_prefix: "/older/", to_path: "/tag/*" }]);
  const hop = await reader("/older/news");
  assert.equal(hop.status, 301, "the folder rule answers");
  assert.equal(new URL(hop.headers.get("location"), worker.url).pathname, "/tag/news");
});

test("an edit into an exact row replaces the plain row", async () => {
  const r = await api("PUT", "/redirects", { from: "/oldest", to: "/", replaces: "/oldest/*" });
  assert.equal(r.status, 204, r.raw);
  assert.equal(plainRow("/oldest/*"), 0, "the plain row is gone");
  assert.equal(plainRow("/oldest"), 1, "the new exact row");
  assert.notEqual((await reader("/oldest/*")).status, 301, "the reader no longer redirects the old path");
});
