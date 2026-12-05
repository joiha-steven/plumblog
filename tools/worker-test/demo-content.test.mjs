// scripts/demo-import fills a fresh site with the demo seed, and a second run changes nothing.
// Real Worker over HTTP; the importer runs as a child process with an owner token.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";

const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const token = `plb_${randomBytes(32).toString("base64url")}`;
let w;

before(async () => {
  w = await startWorker({
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
      // Translations need multilang on until the off-mode language rule is gone (session 9's PR);
      // the importer runs with --no-settings, then the test turns multilang off like the demo.
      `INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}), ('site_lang', '"en"', ${T});`,
      `INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (11, 1, 'seed', '${sha(token)}', 'owner', ${T}, NULL, NULL);`,
    ].join("\n"),
  });
});
after(async () => {
  await w?.stop();
});

const get = async (path) => {
  const r = await fetch(w.url + path, { headers: { authorization: `Bearer ${token}` } });
  return { status: r.status, json: await r.json() };
};
const run = () =>
  spawnSync("node", ["scripts/demo-import", "--site", w.url, "--token", token, "--no-settings"], { encoding: "utf8", timeout: 240_000 });

test("import fills the site, and running it again adds nothing", async () => {
  const first = run();
  assert.equal(first.status, 0, first.stdout + first.stderr);
  const posts = [];
  for (const status of ["published", "draft", "scheduled"]) {
    const r = await get(`/api/v1/posts?status=${status}&limit=100`);
    assert.equal(r.status, 200);
    posts.push(...r.json.items);
  }
  assert.ok(posts.length >= 40, `posts ${posts.length}`);
  assert.ok(posts.some((p) => p.status === "scheduled"));
  assert.ok(posts.some((p) => p.status === "draft"));
  assert.ok(new Set(posts.map((p) => p.lang)).size >= 6);
  const off = await fetch(`${w.url}/api/v1/settings/multilang`, {
    method: "PUT",
    headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
    body: JSON.stringify({ value: "off" }),
  });
  assert.equal(off.status, 204, await off.text());
  assert.equal((await get("/api/v1/media?missing_alt=true")).json.items.length, 0);

  const second = run();
  assert.equal(second.status, 0, second.stdout + second.stderr);
  assert.match(second.stdout, /posts created 0/);
});
