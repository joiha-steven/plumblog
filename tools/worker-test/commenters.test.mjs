// Trusting and blocking a browser (issue #621, C4b) on the real Worker and local D1:
// `GET /api/v1/commenters/{id}` says its state and how many of its comments wait, and
// `PUT /api/v1/commenters/{id}/status` changes it, with `bulk` moving that browser's PENDING rows
// and no other row. Block sends them to spam, trust approves them (and moves the content version).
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


const hash = (n) => sha(`browser-${n}`);
/** A browser (commenter) in the given state; returns its id. */
function browser(n, status = "new") {
  sql(`INSERT INTO commenters (id, key_hash, name, status, created_at) VALUES (${n}, '${hash(n)}', 'B${n}', '${status}', ${T})`);
  return n;
}
/** A comment of that browser (null: none) in the given status; returns its id. */
function add(status, commenter, extra = "") {
  t += 1000;
  sql(
    `INSERT INTO comments (post_id, commenter_id, author_name, body, body_html, status, created_at${extra ? ", edit_locked" : ""}) ` +
      `VALUES (${postId()}, ${commenter ?? "NULL"}, 'N${t}', 'x', '<p>x</p>', '${status}', ${t}${extra ? ", 0" : ""})`,
  );
  return sql("SELECT MAX(id) AS id FROM comments")[0].id;
}
const statusOf = (id) => sql(`SELECT status FROM comments WHERE id = ${id}`)[0].status;
const version = () => sql("SELECT content_version AS v FROM site")[0].v;

test("GET shows a browser's state and how many of its comments wait, and never its key hash", async () => {
  const b = browser(501, "trusted");
  add("pending", b);
  add("pending", b);
  add("approved", b);
  const r = await api("GET", `/commenters/${b}`);
  assert.equal(r.status, 200);
  assert.deepEqual(checkShape(SHAPES, lists, "commenter", r.json), []);
  assert.deepEqual([r.json.id, r.json.status, r.json.pending, r.json.bulk_max], [b, "trusted", 2, 500]);
  assert.ok(!JSON.stringify(r.json).includes(hash(b)));
  assert.equal((await api("GET", "/commenters/999999")).status, 404);
  assert.equal((await api("GET", `/commenters/${b}`, { token: TOK.read })).status, 403);
});

test("a queue item carries the browser's id (or null), and nothing that identifies the browser", async () => {
  const b = browser(502);
  const mine = add("pending", b);
  const old = add("pending", null);
  const r = await api("GET", "/comments/queue?limit=100");
  const item = Object.fromEntries(r.json.comments.map((c) => [c.id, c]));
  assert.equal(item[mine].commenter_id, b);
  assert.equal(item[old].commenter_id, null);
  assert.deepEqual(checkShape(SHAPES, lists, "comment_queue_page", r.json), []);
  assert.ok(!JSON.stringify(r.json).includes(hash(b)), "no key hash");
});

test("block with bulk: only that browser's pending comments go to spam; its approved ones, other browsers' and old ones stay", async () => {
  const b = browser(503, "new");
  const other = browser(504, "new");
  const [p1, p2] = [add("pending", b), add("pending", b)];
  const keep = { approved: add("approved", b), spam: add("spam", b), trashed: add("trashed", b), theirs: add("pending", other), old: add("pending", null) };
  const before = version();
  const r = await api("PUT", `/commenters/${b}/status`, { body: { status: "blocked", bulk: true } });
  assert.equal(r.status, 200);
  assert.deepEqual(checkShape(SHAPES, lists, "commenter_change", r.json), []);
  assert.deepEqual([r.json.status, r.json.moved, r.json.pending], ["blocked", 2, 0]);
  assert.deepEqual([statusOf(p1), statusOf(p2)], ["spam", "spam"]);
  assert.deepEqual([statusOf(keep.approved), statusOf(keep.spam), statusOf(keep.trashed), statusOf(keep.theirs), statusOf(keep.old)], ["approved", "spam", "trashed", "pending", "pending"]);
  assert.equal(sql(`SELECT status FROM commenters WHERE id = ${b}`)[0].status, "blocked");
  assert.equal(sql(`SELECT status FROM commenters WHERE id = ${other}`)[0].status, "new");
  assert.equal(version(), before, "pending to spam changes nothing readers see");
  const log = sql("SELECT actor_id, detail FROM system_log WHERE kind = 'commenter.moderated' ORDER BY id DESC LIMIT 1")[0];
  assert.equal(log.actor_id, 901);
  assert.equal(log.detail, `\ncommenter\t${b}\nold\tnew\nstatus\tblocked\nmoved\t2`);
});

test("block without bulk changes the browser only", async () => {
  const b = browser(505);
  const c = add("pending", b);
  const r = await api("PUT", `/commenters/${b}/status`, { body: { status: "blocked" } });
  assert.deepEqual([r.status, r.json.moved, r.json.pending], [200, 0, 1]);
  assert.equal(statusOf(c), "pending");
});

test("trust with bulk approves that browser's pending comments, locks their edit window and shows them on the page", async () => {
  const b = browser(506);
  const c = add("pending", b);
  const other = add("pending", browser(507));
  const before = version();
  const r = await api("PUT", `/commenters/${b}/status`, { token: TOK.writer, body: { status: "trusted", bulk: true } });
  assert.deepEqual([r.status, r.json.status, r.json.moved, r.json.pending], [200, "trusted", 1, 0]);
  assert.equal(statusOf(c), "approved");
  assert.equal(sql(`SELECT edit_locked FROM comments WHERE id = ${c}`)[0].edit_locked, 1);
  assert.equal(statusOf(other), "pending");
  assert.ok(version() > before, "approved comments move the readers' version");
  const name = sql(`SELECT author_name AS a FROM comments WHERE id = ${c}`)[0].a;
  assert.ok((await (await fetch(`${w.url}${POST}`)).text()).includes(name), "the approved comment is on the page");
});

test("a reset needs no bulk; bulk on a reset, a bad status, a read token, an unknown id are refused and change nothing", async () => {
  const b = browser(508, "blocked");
  const c = add("pending", b);
  const reset = await api("PUT", `/commenters/${b}/status`, { body: { status: "new" } });
  assert.deepEqual([reset.status, reset.json.status], [200, "new"]);
  const bulk = await api("PUT", `/commenters/${b}/status`, { body: { status: "new", bulk: true } });
  assert.deepEqual([bulk.status, bulk.json.error], [400, "input.invalid"]);
  const bad = await api("PUT", `/commenters/${b}/status`, { body: { status: "banned" } });
  assert.deepEqual([bad.status, bad.json.error, bad.json.field], [400, "input.invalid", "status"]);
  const read = await api("PUT", `/commenters/${b}/status`, { token: TOK.read, body: { status: "blocked" } });
  assert.equal(read.status, 403);
  const gone = await api("PUT", "/commenters/999999/status", { body: { status: "blocked" } });
  assert.deepEqual([gone.status, gone.json.error], [404, "store.not_found"]);
  assert.equal(sql(`SELECT status FROM commenters WHERE id = ${b}`)[0].status, "new");
  assert.equal(statusOf(c), "pending");
});

test("one press moves at most 500; the answer says how many still wait", async () => {
  const b = browser(509);
  sql(
    `WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 505) ` +
      `INSERT INTO comments (post_id, commenter_id, author_name, body, body_html, status, created_at) ` +
      `SELECT ${postId()}, ${b}, 'Flood', 'x', '<p>x</p>', 'pending', ${t} + i FROM n`,
  );
  assert.equal((await api("GET", `/commenters/${b}`)).json.pending, 501, "counted up to the cap plus one");
  const r = await api("PUT", `/commenters/${b}/status`, { body: { status: "blocked", bulk: true } });
  assert.deepEqual([r.json.moved, r.json.pending], [500, 5]);
  assert.equal(sql(`SELECT count(*) AS n FROM comments WHERE commenter_id = ${b} AND status = 'spam'`)[0].n, 500);
  // The oldest go first.
  assert.equal(sql(`SELECT min(created_at) AS m FROM comments WHERE commenter_id = ${b} AND status = 'pending'`)[0].m, t + 501);
});

test("the setup read says the limits the Worker enforces and the first missing Turnstile piece; owners only", async () => {
  sql("DELETE FROM settings WHERE key = 'turnstile_site_key'");
  const r = await api("GET", "/comments/setup");
  assert.equal(r.status, 200);
  assert.deepEqual(checkShape(SHAPES, lists, "comment_setup", r.json), []);
  assert.deepEqual([r.json.turnstile, r.json.edit_minutes, r.json.rate_count, r.json.rate_minutes], ["site_key", 15, 5, 10]);
  sql(`INSERT INTO settings (key, value_json, updated_at) VALUES ('turnstile_site_key', '"0x4AAA"', ${T})`);
  assert.notEqual((await api("GET", "/comments/setup")).json.turnstile, "site_key", "a key moves it on to the next missing piece");
  assert.equal((await api("GET", "/comments/setup", { token: TOK.writer })).status, 403);
  assert.equal((await api("GET", "/comments/setup", { token: TOK.read })).status, 403);
});

test("undo is a status-only call back to the old state, and each press leaves the old state in the log", async () => {
  const b = browser(510, "trusted");
  const c = add("pending", b);
  await api("PUT", `/commenters/${b}/status`, { body: { status: "blocked", bulk: true } });
  assert.equal(statusOf(c), "spam");
  const back = await api("PUT", `/commenters/${b}/status`, { body: { status: "trusted" } });
  assert.deepEqual([back.status, back.json.status, back.json.moved], [200, "trusted", 0]);
  assert.equal(sql(`SELECT status FROM commenters WHERE id = ${b}`)[0].status, "trusted");
  assert.equal(statusOf(c), "spam", "rows that moved with the block stay where they went");
  const log = sql("SELECT detail FROM system_log WHERE kind = 'commenter.moderated' ORDER BY id DESC LIMIT 1")[0];
  assert.equal(log.detail, `\ncommenter\t${b}\nold\tblocked\nstatus\ttrusted\nmoved\t0`);
});
