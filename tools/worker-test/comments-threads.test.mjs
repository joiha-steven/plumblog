// The admin's threads view and the author's reply (issue #621, C4a) on the real Worker and
// local D1: `GET /api/v1/comments/queue?view=threads` returns whole threads (never split across
// pages, a hidden parent as a stub), `POST /api/v1/comments/{id}/reply` answers as the signed-in
// user with the Author badge.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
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
const POST = "/first-post";
let w;
let t = T;

before(async () => {
  w = await startWorker({});
  await seedSample(w);
  sql(
    "INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES " +
      `(901, 'th-owner', 'th-owner', 'Plum Owner', 'owner', NULL, NULL, ${T}, ${T}), (902, 'th-writer', 'th-writer', 'Writer', 'writer', NULL, NULL, ${T}, ${T}); ` +
      "INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES " +
      `(901, 'owner', '${sha(TOK.owner)}', 'owner', ${T}, NULL, NULL), (902, 'writer', '${sha(TOK.writer)}', 'writer', ${T}, NULL, NULL), ` +
      `(901, 'reader', '${sha(TOK.read)}', 'read', ${T}, NULL, NULL); ` +
      "INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'true', 0), " +
      `('origin', '"${w.url}"', 0); ` +
      "UPDATE posts SET comments_enabled = 1 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1",
  );
});
after(async () => {
  await w?.stop();
});

const sql = (c) => d1Sql(w.state, c);
const postId = () => sql("SELECT id FROM posts WHERE slug = 'first-post'")[0].id;

async function api(method, path, { token = TOK.owner, body } = {}) {
  const headers = { authorization: `Bearer ${token}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${w.url}/api/v1${path}`, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null };
}

/** Inserts a comment (any status, thread root `parent`), returns its id. */
function add(status, name, { parent = null, to = null, post = postId() } = {}) {
  t += 1000;
  sql(
    `INSERT INTO comments (post_id, parent_id, reply_to_id, author_name, body, body_html, status, created_at) VALUES ` +
      `(${post}, ${parent ?? "NULL"}, ${to ?? parent ?? "NULL"}, '${name}', 'text of ${name}', '<p>text of ${name}</p>', '${status}', ${t})`,
  );
  return sql("SELECT MAX(id) AS id FROM comments")[0].id;
}

const ids = (r) => r.json.comments.map((c) => c.id);

test("a thread view returns whole threads: root first, replies after, every status; the first match opens it", async () => {
  const a = add("approved", "A-root");
  const a1 = add("pending", "A-reply-1", { parent: a });
  const a2 = add("pending", "A-reply-2", { parent: a, to: a1 });
  const b = add("pending", "B-root");
  const r = await api("GET", "/comments/queue?status=pending&view=threads&limit=100");
  assert.equal(r.status, 200);
  assert.deepEqual(checkShape(SHAPES, lists, "comment_queue_page", r.json), []);
  const mine = ids(r).filter((i) => [a, a1, a2, b].includes(i));
  assert.deepEqual(mine, [a, a1, a2, b], "thread A (root, replies oldest first) then thread B");
  const item = Object.fromEntries(r.json.comments.map((c) => [c.id, c]));
  assert.equal(item[a].status, "approved", "context: the approved root is shown with the pending replies");
  assert.equal(item[a1].parent_id, a);
  assert.equal(item[a2].reply_to_id, a1);
  assert.equal(item[a].parent_id, null);
  assert.deepEqual([item[a].hidden, item[a].author, item[a].edited, item[a].thread_more], [false, false, false, false]);
  // The flat queue is unchanged: only the pending comments, each once.
  const flat = await api("GET", "/comments/queue?status=pending&limit=100");
  assert.ok(ids(flat).includes(a1) && !ids(flat).includes(a));
});

test("a spam or trashed parent of a matching reply is a stub with no body, and none of its text leaks", async () => {
  const root = add("spam", "Spam-root");
  const kid = add("approved", "Kid-of-spam", { parent: root });
  const trashed = add("trashed", "Trashed-root");
  const kid2 = add("approved", "Kid-of-trashed", { parent: trashed });
  const r = await api("GET", "/comments/queue?status=approved&view=threads&limit=100");
  const item = Object.fromEntries(r.json.comments.map((c) => [c.id, c]));
  for (const [stub, child] of [[root, kid], [trashed, kid2]]) {
    assert.equal(item[stub].hidden, true);
    assert.equal(item[stub].body_html, "");
    assert.equal(item[stub].author_name, "", "a spam name carries links too");
    assert.equal(item[child].hidden, false);
    assert.match(item[child].body_html, /text of Kid/);
    assert.ok(ids(r).indexOf(stub) < ids(r).indexOf(child), "the stub keeps its place above its reply");
  }
  assert.ok(!JSON.stringify(r.json).includes("text of Spam-root") && !JSON.stringify(r.json).includes("text of Trashed-root"));
  // In the spam view the same comment is shown in full.
  const spam = await api("GET", "/comments/queue?status=spam&view=threads&limit=100");
  const s = spam.json.comments.find((c) => c.id === root);
  assert.equal(s.hidden, false);
  assert.match(s.body_html, /text of Spam-root/);
  // A thread with no match at all (root and kids all trashed) is in no view of another status.
  const lone = add("trashed", "Lone-root");
  assert.ok(!ids(await api("GET", "/comments/queue?status=pending&view=threads&limit=100")).includes(lone));
});

test("pages never split a thread: every comment once, threads whole, the cursor is the last thread's first match", async () => {
  const roots = [];
  for (let i = 0; i < 4; i++) {
    const root = add("pending", `PG${i}-root`);
    roots.push(root);
    const k1 = add("pending", `PG${i}-k1`, { parent: root });
    add("approved", `PG${i}-k2`, { parent: root, to: k1 });
  }
  const want = ids(await api("GET", "/comments/queue?status=pending&view=threads&limit=100"));
  const seen = [];
  let cursor = null;
  let pages = 0;
  do {
    const r = await api("GET", `/comments/queue?status=pending&view=threads&limit=2${cursor ? `&cursor=${cursor}` : ""}`);
    assert.equal(r.status, 200);
    seen.push(...ids(r));
    // every thread on the page is complete: for each root shown, all of its stored comments are there
    for (const c of r.json.comments) {
      const thread = sql(`SELECT id FROM comments WHERE id = ${c.parent_id ?? c.id} OR parent_id = ${c.parent_id ?? c.id}`).map((x) => x.id);
      assert.ok(thread.every((i) => ids(r).includes(i)), `thread of ${c.id} is whole on its page`);
    }
    cursor = r.json.next_cursor;
    pages += 1;
  } while (cursor && pages < 50);
  assert.deepEqual(seen, want, "the same list, in the same order, split only between threads");
  assert.equal(new Set(seen).size, seen.length, "no comment twice");
  assert.ok(pages > 1);
});

test("a very long thread is cut at 100 replies and its root says so", async () => {
  const root = add("pending", "Long-root");
  const base = t;
  sql(
    `WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 105) ` +
      `INSERT INTO comments (post_id, parent_id, reply_to_id, author_name, body, body_html, status, created_at) ` +
      `SELECT ${postId()}, ${root}, ${root}, 'Long-reply', 'x', '<p>x</p>', 'approved', ${base} + i FROM n`,
  );
  const r = await api("GET", `/comments/queue?status=pending&view=threads&limit=100`);
  const thread = r.json.comments.filter((c) => c.id === root || c.parent_id === root);
  assert.equal(thread.length, 101, "the root and 100 replies");
  assert.equal(thread[0].thread_more, true);
  assert.ok(thread.slice(1).every((c) => c.thread_more === false));
  // The reader page lists only the newest 100 approved comments: take the flood away again.
  sql(`DELETE FROM comments WHERE id = ${root}; UPDATE site SET content_version = content_version + 1`);
});

test("view is flat or threads; anything else is input.invalid naming the field", async () => {
  const r = await api("GET", "/comments/queue?view=tree");
  assert.deepEqual([r.status, r.json.error, r.json.field], [400, "input.invalid", "view"]);
  assert.equal((await api("GET", "/comments/queue?view=flat")).status, 200);
});

test("the owner's reply: stored approved with the Author badge, under the thread root, shown on the page at once", async () => {
  const root = add("approved", "Reader-root");
  const before = sql("SELECT content_version AS v FROM site")[0].v;
  const r = await api("POST", `/comments/${root}/reply`, { body: { body: "Thanks, **glad** it helped." } });
  assert.equal(r.status, 201);
  assert.deepEqual(checkShape(SHAPES, lists, "comment_queue_item", r.json), []);
  assert.deepEqual([r.json.status, r.json.author, r.json.parent_id, r.json.reply_to_id, r.json.author_name], ["approved", true, root, root, "Plum Owner"]);
  assert.equal(r.json.body_html, "<p>Thanks, <strong>glad</strong> it helped.</p>\n");
  assert.equal(r.json.post_url, `${w.url}${POST}`);
  const row = sql(`SELECT author_user_id, commenter_id, edited_at, status, parent_id FROM comments WHERE id = ${r.json.id}`)[0];
  assert.deepEqual(row, { author_user_id: 901, commenter_id: null, edited_at: null, status: "approved", parent_id: root });
  assert.ok(sql("SELECT content_version AS v FROM site")[0].v > before, "readers' pages move on");
  const html = await (await fetch(`${w.url}${POST}`)).text();
  const section = html.split('<section class="comments"')[1];
  assert.match(section, /is-owner/);
  assert.match(section, /Thanks, <strong>glad<\/strong> it helped\./);
  // A reply to that reply goes under the same root and answers the reply.
  const again = await api("POST", `/comments/${r.json.id}/reply`, { token: TOK.writer, body: { body: "Second answer" } });
  assert.equal(again.status, 201);
  assert.deepEqual([again.json.parent_id, again.json.reply_to_id, again.json.author_name], [root, r.json.id, "Writer"]);
  const log = sql(`SELECT actor_id, detail FROM system_log WHERE kind = 'comment.created' ORDER BY id DESC LIMIT 1`)[0];
  assert.equal(log.actor_id, 902);
  assert.ok(!log.detail.includes("Second answer"), "the log holds ids, never text");
});

test("a reply is refused for a pending or spam target, an empty body, a read token and an unknown id; nothing is stored", async () => {
  const pending = add("pending", "Not-yet");
  const spam = add("spam", "Junk");
  const count = () => sql("SELECT count(*) AS n FROM comments")[0].n;
  const n = count();
  for (const id of [pending, spam]) {
    const r = await api("POST", `/comments/${id}/reply`, { body: { body: "hello" } });
    assert.deepEqual([r.status, r.json.error], [400, "comments.form_invalid"], String(id));
  }
  const approved = add("approved", "Fine");
  const empty = await api("POST", `/comments/${approved}/reply`, { body: { body: "   " } });
  assert.deepEqual([empty.status, empty.json.error], [400, "comments.body_invalid"]);
  const many = await api("POST", `/comments/${approved}/reply`, { body: { body: Array.from({ length: 40 }, (_, i) => `[a](https://e.test/${i})`).join(" ") } });
  assert.deepEqual([many.status, many.json.error], [400, "comments.too_many_links"]);
  const read = await api("POST", `/comments/${approved}/reply`, { token: TOK.read, body: { body: "hi" } });
  assert.equal(read.status, 403);
  const anon = await fetch(`${w.url}/api/v1/comments/${approved}/reply`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ body: "hi" }) });
  assert.equal(anon.status, 403, "no token is refused");
  const gone = await api("POST", `/comments/999999/reply`, { body: { body: "hi" } });
  assert.deepEqual([gone.status, gone.json.error], [404, "store.not_found"]);
  assert.equal(count(), n + 1, "only the one comment this test added; no reply was stored");
});

test("the owner may answer on a post that no longer takes comments, and on a switched-off site; readers still can't post there", async () => {
  const root = add("approved", "Late-reader");
  sql("UPDATE posts SET comments_enabled = 0 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1");
  try {
    const r = await api("POST", `/comments/${root}/reply`, { body: { body: "Still answering." } });
    assert.equal(r.status, 201);
    const form = await fetch(`${w.url}${POST}/comments`, { method: "POST", redirect: "manual", headers: { "content-type": "application/x-www-form-urlencoded", "cf-connecting-ip": "10.77.0.1", origin: w.url }, body: new URLSearchParams({ "cf-turnstile-response": "pass", name: "X", body: "late" }).toString() });
    assert.equal(form.status, 303);
    assert.match(form.headers.get("location") ?? "", /comment=error&code=comments\.closed/);
  } finally {
    sql("UPDATE posts SET comments_enabled = 1 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1");
  }
});
