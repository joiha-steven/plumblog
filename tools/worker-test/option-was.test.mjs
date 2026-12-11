// A renamed option (`was`, decision 2026-12-10-option-keys-across-updates) through the real Worker: the options
// answer the admin's form reads carries the old key's value under the new key, the way the page resolves it.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { themeDoc } from "./package-theme.mjs";

const T = Date.now();
const sha = (b) => createHash("sha256").update(b).digest("hex");
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
const seedSql = [
  "INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES " +
    `(1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 'boss', '${sha(OWNER)}', 'owner', ${T}, NULL, NULL);`,
].join("\n");

let w;
before(async () => {
  w = await startWorker({ seedSql });
});
after(async () => {
  await w?.stop();
});

const call = async (method, path, body) => {
  const res = await fetch(`${w.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${OWNER}`, origin: w.url, ...(body === undefined ? {} : { "content-type": "application/json" }) },
    body: body === undefined ? undefined : typeof body === "string" ? body : JSON.stringify(body),
  });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
};
const stored = async (key, json) => {
  const res = await fetch(`${w.url}/__option?owner=theme&id=paper&key=${key}`, { method: "POST", body: json });
  assert.equal(res.status, 200, await res.text());
};
const options = async () => {
  const r = await call("GET", "/themes/paper/options");
  assert.equal(r.status, 200, r.text);
  return r.json.options;
};

test("the options answer carries a renamed option's old value under the new key, only when the page would use it", async () => {
  // spring's excerpt_words (0..120, step 5) becomes teaser_words, was = "excerpt_words".
  const doc = themeDoc("1.0.0", {
    manifest: (m) => {
      m.options.teaser_words = { ...m.options.excerpt_words, was: "excerpt_words" };
      delete m.options.excerpt_words;
    },
  });
  const made = await call("POST", "/packages/themes", Buffer.from(JSON.stringify(doc)).toString());
  assert.equal(made.status, 201, made.text);
  const on = await call("PUT", "/packages/themes/active", { id: "test/paper", version: "1.0.0" });
  assert.equal(on.status, 200, on.text);

  assert.equal((await options()).teaser_words, undefined, "nothing stored: nothing carried");
  await stored("excerpt_words", "35");
  const o = await options();
  assert.equal(o.teaser_words, 35, "the old key's value, as the page reads it");
  assert.equal(o.excerpt_words, 35, "the old row itself is untouched");
  // A value the new declaration refuses is not shown: the form gets the default, as the page does.
  await stored("excerpt_words", "999");
  assert.equal((await options()).teaser_words, undefined);
  // The new key's own row wins.
  await stored("excerpt_words", "35");
  await stored("teaser_words", "10");
  assert.equal((await options()).teaser_words, 10);
});
