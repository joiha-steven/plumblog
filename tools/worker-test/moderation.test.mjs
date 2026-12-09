// Comment moderation over /api/v1 (issue #179) on the real Worker and local D1: a reader's
// comment (posted through the real form, Turnstile faked locally) waits in the queue, is
// hidden from the post page, and shows there once approved through the API (the page cache
// moves to the new content version). Spam and delete hide it again; a writer may moderate,
// a read token may not.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { after, before, test } from "node:test";

import * as gen from "../../web/admin/src/api/model.gen.ts";
import { checkShape } from "../shape-check.mjs";
import { d1Sql, seedSample, startWorker } from "./harness.mjs";

const { SHAPES, ...rest } = gen;
const lists = Object.fromEntries(Object.entries(rest).filter(([, v]) => Array.isArray(v)));
const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const plb = () => `plb_${randomBytes(32).toString("base64url")}`;
const TOK = { owner: plb(), writer: plb(), read: plb() };
const SITE_KEY = "1x00000000000000000000AA";
const POST = "/first-post";

let w, stub;
let ip = 0;

before(async () => {
  stub = createServer((req, res) => {
    req.resume();
    req.on("end", () => {
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ success: true, hostname: "127.0.0.1", "error-codes": [] }));
    });
  });
  await new Promise((ok) => stub.listen(0, "127.0.0.1", ok));
  w = await startWorker({ vars: { TURNSTILE_SECRET: "stub-secret-value", TURNSTILE_VERIFY_URL: `http://127.0.0.1:${stub.address().port}/verify` } });
  await seedSample(w);
  sql(
    "INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES " +
      `(901, 'mod-owner', 'mod-owner', 'Owner', 'owner', NULL, NULL, ${T}, ${T}), (902, 'mod-writer', 'mod-writer', 'Writer', 'writer', NULL, NULL, ${T}, ${T}); ` +
      "INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES " +
      `(901, 'owner', '${sha(TOK.owner)}', 'owner', ${T}, NULL, NULL), (902, 'writer', '${sha(TOK.writer)}', 'writer', ${T}, NULL, NULL), ` +
      `(901, 'reader', '${sha(TOK.read)}', 'read', ${T}, NULL, NULL); ` +
      "INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'true', 0), " +
      `('origin', '"${w.url}"', 0), ('turnstile_site_key', '"${SITE_KEY}"', 0); ` +
      "UPDATE posts SET comments_enabled = 1 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1",
  );
});
after(async () => {
  await w?.stop();
  stub?.close();
});

const sql = (command) => d1Sql(w.state, command);
const page = () => fetch(`${w.url}${POST}`);
const commentsOf = (html) => html.split('<section class="comments"')[1]?.split("</section>")[0] ?? "";

async function api(method, path, { token = TOK.owner, body } = {}) {
  const headers = { authorization: `Bearer ${token}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null };
}

/** Posts the reader form from a fresh address; returns the new comment's id. */
async function submit(name, body) {
  ip += 1;
  const res = await fetch(`${w.url}${POST}/comments`, {
    method: "POST",
    redirect: "manual",
    headers: { "content-type": "application/x-www-form-urlencoded", "cf-connecting-ip": `10.9.0.${ip}` },
    body: new URLSearchParams({ "cf-turnstile-response": "pass", name, body }).toString(),
  });
  await res.arrayBuffer();
  assert.equal(res.status, 303);
  assert.match(res.headers.get("location") ?? "", /\?comment=pending#comments$/);
  return sql("SELECT id FROM comments ORDER BY id DESC LIMIT 1")[0].id;
}

test("approve through the API: the queue lists it, then the post page shows it (cache refreshed)", async () => {
  const id = await submit("Queue Reader", "Parked **for** review");
  const first = await page();
  assert.ok(!commentsOf(await first.text()).includes("Parked"), "pending is hidden"); // the page now carries a "Waiting for approval" label for the script, so the text here must not be that
  assert.equal((await page()).headers.get("x-plumblog-cache"), "hit");

  const counts = await api("GET", "/comments/counts");
  assert.equal(counts.status, 200);
  assert.deepEqual(checkShape(SHAPES, lists, "comment_counts", counts.json), []);
  assert.ok(counts.json.pending >= 1);

  const q = await api("GET", "/comments/queue");
  assert.equal(q.status, 200);
  assert.deepEqual(checkShape(SHAPES, lists, "comment_queue_page", q.json), []);
  const item = q.json.comments.find((c) => c.id === id);
  console.log("queue item:", JSON.stringify(item));
  assert.equal(item.status, "pending");
  assert.equal(item.author_name, "Queue Reader");
  assert.equal(item.body_html, "<p>Parked <strong>for</strong> review</p>\n");
  assert.equal(item.post_url, `${w.url}${POST}`);
  assert.equal(item.post_status, "published");
  const [post] = sql("SELECT id, title FROM posts WHERE slug = 'first-post'");
  assert.equal(item.post_id, post.id);
  assert.equal(item.post_title, post.title);

  const ok = await api("PUT", `/comments/${id}/status`, { body: { status: "approved" } });
  assert.equal(ok.status, 204);
  const after = await page();
  assert.equal(after.headers.get("x-plumblog-cache"), "miss", "new content version, new key");
  const section = commentsOf(await after.text());
  assert.match(section, new RegExp(`<li class="comment" id="c${id}">`));
  assert.match(section, /<p>Parked <strong>for<\/strong> review<\/p>/);

  const log = sql(`SELECT actor_id, detail FROM system_log WHERE kind = 'comment.moderated' ORDER BY id DESC LIMIT 1`);
  assert.deepEqual(log, [{ actor_id: 901, detail: `\ncomment\t${id}\npost\t${post.id}\nstatus\tapproved` }]);
  const approved = await api("GET", "/comments/queue?status=approved");
  assert.ok(approved.json.comments.some((c) => c.id === id && c.status === "approved"));
  assert.ok(!(await api("GET", "/comments/queue")).json.comments.some((c) => c.id === id));
});

test("a writer marks it spam (hidden again), then deletes it; unknown ids are 404", async () => {
  const id = await submit("Spam Reader", "Buy things");
  assert.equal((await api("PUT", `/comments/${id}/status`, { token: TOK.writer, body: { status: "approved" } })).status, 204);
  assert.ok(commentsOf(await (await page()).text()).includes("Buy things"));

  assert.equal((await api("PUT", `/comments/${id}/status`, { token: TOK.writer, body: { status: "spam" } })).status, 204);
  assert.ok(!commentsOf(await (await page()).text()).includes("Buy things"), "spam is hidden");
  const spam = await api("GET", "/comments/queue?status=spam", { token: TOK.writer });
  assert.ok(spam.json.comments.some((c) => c.id === id));

  assert.equal((await api("DELETE", `/comments/${id}`, { token: TOK.writer })).status, 204);
  assert.equal(sql(`SELECT count(*) AS n FROM comments WHERE id = ${id}`)[0].n, 0);
  const log = sql("SELECT actor_id, detail FROM system_log WHERE kind = 'comment.moderated' ORDER BY id DESC LIMIT 1");
  assert.deepEqual(log[0].actor_id, 902);
  assert.match(log[0].detail, /status\tdeleted$/);

  const gone = await api("DELETE", `/comments/${id}`);
  assert.deepEqual([gone.status, gone.json.error], [404, "store.not_found"]);
  const missing = await api("PUT", `/comments/${id}/status`, { body: { status: "trashed" } });
  assert.deepEqual([missing.status, missing.json.error], [404, "store.not_found"]);
});

test("bad status, bad cursor and bad limit are input.invalid naming the field; nothing changes", async () => {
  const id = await submit("Input Reader", "Still pending");
  for (const status of ["pending", "deleted", "nope", ""]) {
    const r = await api("PUT", `/comments/${id}/status`, { body: { status } });
    assert.deepEqual([r.status, r.json.error, r.json.field], [400, "input.invalid", "status"], status);
  }
  assert.equal(sql(`SELECT status FROM comments WHERE id = ${id}`)[0].status, "pending");
  for (const [qs, field] of [["status=nope", "status"], ["cursor=zz", "cursor"], ["limit=0", "limit"], ["limit=101", "limit"]]) {
    const r = await api("GET", `/comments/queue?${qs}`);
    assert.deepEqual([r.status, r.json.error, r.json.field], [400, "input.invalid", field], qs);
  }
});

test("the queue pages by cursor, oldest first, every comment once", async () => {
  for (let i = 0; i < 3; i++) await submit(`Pager ${i}`, `Paged ${i}`);
  const seen = [];
  let cursor = null;
  for (let n = 0; n < 50; n++) {
    const r = await api("GET", `/comments/queue?limit=1${cursor ? `&cursor=${cursor}` : ""}`);
    assert.equal(r.status, 200);
    seen.push(...r.json.comments.map((c) => c.id));
    cursor = r.json.next_cursor;
    if (!cursor) break;
  }
  const want = sql("SELECT id FROM comments WHERE status = 'pending' ORDER BY created_at, id").map((r) => r.id);
  assert.deepEqual(seen, want);
  assert.equal((await api("GET", "/comments/counts")).json.pending, want.length);
});

test("counts stop at the cap: a flood is answered with `cap`, which means \"that many or more\"", async () => {
  const [post] = sql("SELECT id FROM posts WHERE status = 'published' LIMIT 1");
  const before = (await api("GET", "/comments/counts")).json;
  assert.ok(before.cap > 0 && before.pending < before.cap);
  sql(
    `WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ${before.cap + 50}) ` +
      `INSERT INTO comments (post_id, author_name, body, status, created_at) SELECT ${post.id}, 'Flood', 'x', 'spam', ${T} + i FROM n;`,
  );
  const after = (await api("GET", "/comments/counts")).json;
  assert.equal(after.spam, after.cap);
  assert.equal(after.pending, before.pending);
});

test("a comment on a post readers cannot open has its status and no link", async () => {
  const [draft] = sql("SELECT id, title FROM posts WHERE slug = 'slow-mornings'");
  sql(
    `UPDATE posts SET status = 'draft', published_at = NULL WHERE id = ${draft.id}; ` +
      `INSERT INTO comments (post_id, parent_id, author_name, body, body_html, status, created_at) VALUES (${draft.id}, NULL, 'Late Reader', 'On a draft', NULL, 'pending', ${T});`,
  );
  const id = sql("SELECT id FROM comments ORDER BY id DESC LIMIT 1")[0].id;
  let item;
  for (let cursor = null, n = 0; !item && n < 50; n++) {
    const r = await api("GET", `/comments/queue?limit=100${cursor ? `&cursor=${cursor}` : ""}`);
    assert.deepEqual(checkShape(SHAPES, lists, "comment_queue_page", r.json), []);
    item = r.json.comments.find((c) => c.id === id);
    cursor = r.json.next_cursor;
    if (!cursor) break;
  }
  console.log("draft item:", JSON.stringify(item));
  assert.equal(item.post_status, "draft");
  assert.equal(item.post_url, null);
  assert.equal(item.post_title, draft.title);
  assert.equal(item.body_html, "<p>On a draft</p>\n", "a row without stored HTML is rendered");
  assert.equal((await api("DELETE", `/comments/${id}`)).status, 204);
});

test("a read token cannot moderate or read the queue; anonymous is 401; nothing changes", async () => {
  const id = await submit("Guarded Reader", "Not for read tokens");
  for (const [method, path, body] of [
    ["GET", "/comments/queue"],
    ["GET", "/comments/counts"],
    ["PUT", `/comments/${id}/status`, { status: "approved" }],
    ["DELETE", `/comments/${id}`],
  ]) {
    const r = await api(method, path, { token: TOK.read, body });
    assert.deepEqual([r.status, r.json.error], [403, "auth.forbidden"], `${method} ${path}`);
    // Same-origin, so the CSRF check passes and the answer is about who is asking.
    const anon = await fetch(`${w.url}/api/v1${path}`, { method, headers: { origin: w.url } });
    assert.equal(anon.status, 401, `${method} ${path} anonymous`);
  }
  assert.equal(sql(`SELECT status FROM comments WHERE id = ${id}`)[0].status, "pending");
});

test("MCP lists the moderation tools for the owner", async () => {
  const res = await fetch(`${w.url}/mcp`, {
    method: "POST",
    headers: { authorization: `Bearer ${TOK.owner}`, "content-type": "application/json", accept: "application/json, text/event-stream" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" }),
  });
  const names = (await res.json()).result.tools.map((t) => t.name);
  for (const n of ["comment_queue", "comment_counts", "comment_moderate", "comment_delete", "webhook_list", "webhook_create", "webhook_update", "webhook_delete", "webhook_rotate_secret"]) {
    assert.ok(names.includes(n), n);
  }
});
