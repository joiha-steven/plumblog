// What the content-version triggers of migration 0039 cost D1 (the Free plan writes 100k rows a
// day): `meta.rows_written` per request for the saves an owner makes most, as the test build logs
// them (`d1.rows <name> written=<n>`). Prints one `rows <case> <n>` line per case so the same file
// run on an older build gives the "before" column. The version bump is one row per statement
// that changes something readers see, never one per row a statement touches.
import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const SESSION = randomBytes(32).toString("base64url");
let w;

before(async () => {
  w = await startWorker();
  w.exec(`INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (101, 'vr-olga', 'vr-olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
    INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha256hex(SESSION)}', 101, ${T}, ${T + DAY});`);
});
after(async () => {
  await w?.stop();
});

/** One request as the owner; the rows D1 wrote for it, once its log line is in. */
async function measure(method, path, body) {
  const lines = () => (w.log().match(/\[wrangler:info\] [A-Z]+ \/api\//g) ?? []).length;
  const seen = lines();
  const mark = w.log().length;
  const res = await fetch(w.url + path, {
    method,
    headers: { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}`, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  assert.ok(res.status < 300, `${method} ${path}: ${res.status} ${text}`);
  for (let i = 0; i < 200 && lines() <= seen; i++) await sleep(50);
  const rows = [...w.log().slice(mark).matchAll(/d1\.rows \S+ written=(\d+)/g)].reduce((t, m) => t + Number(m[1]), 0);
  return { json: text.startsWith("{") ? JSON.parse(text) : null, rows };
}

const results = [];
const record = (name, r) => {
  results.push([name, r.rows]);
  console.log(`rows ${name} ${r.rows}`);
  return r;
};
const post = (slug, status, extra = {}) =>
  measure("POST", "/api/v1/posts", { lang: "en", slug, title: slug, markdown: "Some text.", status, client_id: randomUUID(), ...extra });

test("rows written per typical save", async () => {
  const tag = (await measure("POST", "/api/v1/tags", { slug: "vr-tag", name: "Tag" })).json;
  const draft = record("draft create", await post("vr-draft", "draft"));
  record("draft save (text)", await measure("PATCH", `/api/v1/posts/${draft.json.id}`, { expected_version: draft.json.version, markdown: "Other text." }));
  const live = record("published create (1 tag)", await post("vr-live", "published", { tags: [tag.id] }));
  const saved = record("published save (text)", await measure("PATCH", `/api/v1/posts/${live.json.id}`, { expected_version: live.json.version, markdown: "New text." }));
  record("published save (title)", await measure("PATCH", `/api/v1/posts/${live.json.id}`, { expected_version: saved.json.version, title: "New title" }));
  for (let i = 0; i < 20; i++) await post(`vr-bulk-${i}`, "published", { tags: [tag.id] });
  record("tag rename (21 live posts)", await measure("PATCH", `/api/v1/tags/${tag.id}`, { name: "Renamed" }));
  w.exec(`INSERT INTO comments (post_id, author_name, body, status, created_at) VALUES (${live.json.id}, 'A', 'B', 'pending', ${T})`);
  const c = w.query("SELECT MAX(id) AS id FROM comments")[0].id;
  record("comment approve", await measure("PUT", `/api/v1/comments/${c}/status`, { status: "approved" }));
  record("setting put", await measure("PUT", "/api/v1/settings/site_description", { value: "About" }));
  record("trash published", await measure("POST", `/api/v1/posts/${live.json.id}/trash`, {}));
  console.log(`rows table\n${results.map(([n, r]) => `| ${n} | ${r} |`).join("\n")}`);
});
