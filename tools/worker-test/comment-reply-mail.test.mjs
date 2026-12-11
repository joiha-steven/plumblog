// The reply notice (#621 phase 3b): when a reply is approved under a comment whose author has an
// active subscription, the cron mails that address once (reply, link, one-click unsubscribe
// headers), never the reply's own author, never while the switch is off, and at most 3 rows a run.
// Real Worker over HTTP, local D1; PLUMBLOG_TEST_MAIL_URL stands in for the Email binding.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { after, before, test } from "node:test";

import { d1Sql, startWorker } from "./harness.mjs";
import { NORMAL, assertWithinBudget, cron, jobRuns } from "./subreq.mjs";

const POST = "/first-post";
const SUBSCRIBER = "answered.secret-3b7e@example.com";
const REPLY_WORDS = "A reply the subscriber should see";
const DAY = 86_400_000;
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER_SESSION = randomBytes(32).toString("base64url");
const owner = { cookie: `__Host-plumblog_session=${OWNER_SESSION}` };

let w, stub, box, root, postId;
const sql = (s) => d1Sql(w.state, s);
const setting = (key, json) => sql(`INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('${key}', '${json}', 0); UPDATE site SET content_version = content_version + 1`);
const outbox = () => sql("SELECT id, comment_id FROM comment_reply_mail ORDER BY id");

/** A comment on the post; returns its id. `sub` gives it an active subscription for that address. */
function comment({ status = "approved", parent = null, commenter = null, name = "Reader", body = "Words", sub = null } = {}) {
  sql(`INSERT INTO comments (post_id, parent_id, author_name, body, status, created_at, commenter_id) VALUES (${postId}, ${parent ?? "NULL"}, '${name}', '${body}', '${status}', ${Date.now()}, ${commenter ?? "NULL"})`);
  const id = sql("SELECT max(id) id FROM comments")[0].id;
  if (sub) sql(`INSERT INTO comment_subscriptions (comment_id, email, status, confirm_sent_at, created_at) VALUES (${id}, '${sub}', 'active', 1, ${Date.now()})`);
  return id;
}
const reset = () => sql("DELETE FROM comment_reply_mail");
const mailbox = () => {
  const got = [];
  const server = createServer((req, res) => {
    let b = "";
    req.on("data", (c) => (b += c));
    req.on("end", () => {
      got.push(JSON.parse(b));
      res.writeHead(200).end("x");
    });
  });
  return new Promise((ok) => server.listen(0, "127.0.0.1", () => ok({ got, server, url: `http://127.0.0.1:${server.address().port}/mail` })));
};

before(async () => {
  stub = createServer((req, res) => res.end("{}"));
  await new Promise((ok) => stub.listen(0, "127.0.0.1", ok));
  box = await mailbox();
  w = await startWorker({ vars: { TURNSTILE_SECRET: "stub", TURNSTILE_VERIFY_URL: `http://127.0.0.1:${stub.address().port}/verify`, PLUMBLOG_TEST_MAIL_URL: box.url } });
  assert.equal((await fetch(`${w.url}/__seed`, { method: "POST" })).status, 200);
  sql(
    "INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'true', 0), " +
      `('origin', '"${w.url}"', 0), ('site_title', '"Plum Test Site"', 0), ('cloudflare_plan', '"paid"', 0), ('mail_from', '"blog@example.com"', 0); ` +
      "UPDATE posts SET comments_enabled = 1 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1",
  );
  postId = sql("SELECT id FROM posts WHERE slug = 'first-post'")[0].id;
  const ownerId = sql("SELECT id FROM users WHERE role = 'owner' ORDER BY id LIMIT 1")[0].id;
  sql(`INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER_SESSION)}', ${ownerId}, 0, ${Date.now() + DAY})`);
  sql("INSERT INTO commenters (id, key_hash, name, created_at) VALUES (1, 'k1', 'One', 0), (2, 'k2', 'Two', 0)");
});
after(async () => {
  await w?.stop();
  stub?.close();
  box?.server.closeAllConnections();
  box?.server.close();
});

test("the switch off: a reply queues nothing and nothing is mailed", async () => {
  root = comment({ commenter: 1, sub: SUBSCRIBER });
  comment({ parent: root, commenter: 2, name: "Mia", body: REPLY_WORDS });
  assert.deepEqual(outbox(), [], "no row while the switch is off");
  await cron(w, NORMAL);
  assert.equal(box.got.length, 0);
});

test("empty outbox with the switch on: nothing is mailed", async () => {
  setting("mail_replies", "true");
  await cron(w, NORMAL);
  assert.equal(box.got.length, 0);
});

test("an approved reply mails the subscriber once: name, excerpt, link to the reply, one-click headers", async () => {
  const reply = comment({ parent: root, commenter: 2, name: "Mia", body: REPLY_WORDS });
  assert.deepEqual(outbox().map((r) => r.comment_id), [reply]);
  await cron(w, NORMAL);
  assert.equal(box.got.length, 1);
  const m = box.got[0];
  assert.equal(m.to, SUBSCRIBER);
  assert.equal(m.from, "blog@example.com");
  assert.match(m.subject, /Plum Test Site/);
  assert.match(m.subject, /Mia/);
  assert.ok(m.text.includes(REPLY_WORDS), "the public reply's excerpt");
  assert.ok(m.text.includes(`${w.url}${POST}#c${reply}`), "link to the reply");
  const stop = m.text.match(/\/comments\/subscription\/unsubscribe\?t=[0-9]+\.[0-9a-f]{64}/)[0];
  assert.deepEqual(m.headers, { "List-Unsubscribe": `<${w.url}${stop}>`, "List-Unsubscribe-Post": "List-Unsubscribe=One-Click" });
  assert.deepEqual(outbox(), []);
  await cron(w, NORMAL);
  assert.equal(box.got.length, 1, "sent once");
  const res = await fetch(`${w.url}${stop}`, { method: "POST", headers: { "content-type": "application/x-www-form-urlencoded" }, body: "List-Unsubscribe=One-Click" });
  assert.equal(res.status, 200);
  assert.equal(sql("SELECT count(*) n FROM comment_subscriptions")[0].n, 0, "the one-click link works");
});

test("the reply's own author is never mailed: same browser, or the same address", async () => {
  reset();
  box.got.length = 0;
  root = comment({ commenter: 1, sub: SUBSCRIBER });
  comment({ parent: root, commenter: 1, name: "Self", body: "Answering myself" });
  const other = comment({ parent: root, commenter: 2, name: "Same", body: "Same address" });
  sql(`INSERT INTO comment_subscriptions (comment_id, email, status, confirm_sent_at, created_at) VALUES (${other}, '${SUBSCRIBER}', 'active', 1, ${Date.now()})`);
  assert.equal(outbox().length, 2);
  await cron(w, NORMAL);
  assert.equal(box.got.length, 0);
  assert.deepEqual(outbox(), [], "both rows are dropped");
});

test("no permission to be mailed: an unconfirmed row, a waiting reply, or an unsubscribed address gets nothing", async () => {
  reset();
  const pendingSub = comment({ commenter: 1 });
  sql(`INSERT INTO comment_subscriptions (comment_id, email, status, created_at) VALUES (${pendingSub}, 'pending@example.com', 'pending', ${Date.now()})`);
  comment({ parent: pendingSub, commenter: 2 });
  const live = comment({ commenter: 1, sub: SUBSCRIBER });
  const waiting = comment({ status: "pending", parent: live, commenter: 2, body: "Waiting reply" });
  assert.deepEqual(outbox(), [], "neither queues");
  const headers = { "content-type": "application/json", origin: w.url, ...owner };
  const ok = await fetch(`${w.url}/api/v1/comments/${waiting}/status`, { method: "PUT", headers, body: JSON.stringify({ status: "approved" }) });
  assert.ok(ok.ok, `approve: ${ok.status}`);
  assert.deepEqual(outbox().map((r) => r.comment_id), [waiting], "the owner's approval queues it");
  sql("DELETE FROM comment_subscriptions");
  await cron(w, NORMAL);
  assert.equal(box.got.length, 0, "the address unsubscribed before the run");
  assert.deepEqual(outbox(), []);
});

test("the gate shut at run time (switch off, anonymity) drops the rows unsent", async () => {
  for (const [key, value, undo] of [["mail_replies", "false", "true"], ["anonymity", "true", "false"]]) {
    reset();
    const r = comment({ commenter: 1, sub: SUBSCRIBER });
    comment({ parent: r, commenter: 2, body: "Reply while on" });
    assert.equal(outbox().length, 1, key);
    setting(key, value);
    await cron(w, NORMAL);
    assert.equal(box.got.length, 0, key);
    assert.deepEqual(outbox(), [], key);
    setting(key, undo);
  }
  sql("DELETE FROM settings WHERE key = 'anonymity'");
});

test("the send cap: three rows a run, the rest wait for the next run", async () => {
  reset();
  box.got.length = 0;
  const r = comment({ commenter: 1, sub: SUBSCRIBER });
  for (let i = 0; i < 5; i++) comment({ parent: r, commenter: 2, name: `N${i}`, body: `Reply ${i}` });
  assert.equal(outbox().length, 5);
  await cron(w, NORMAL);
  assert.equal(box.got.length, 3);
  assert.equal(outbox().length, 2);
  await cron(w, NORMAL);
  assert.equal(box.got.length, 5);
  assert.deepEqual(outbox(), []);
});

test("the address is on no page, API answer, system log, webhook row or log line; the budget holds", async () => {
  const paths = [POST, "/", "/feed.xml", "/api/v1/comments/queue", "/api/v1/comments/setup", "/api/v1/settings", "/api/v1/syslog"];
  for (const p of paths) assert.ok(!(await (await fetch(`${w.url}${p}`, { headers: owner })).text()).toLowerCase().includes(SUBSCRIBER), p);
  for (const t of ["system_log", "webhook_deliveries", "comment_events", "comment_reply_mail", "comments"]) {
    assert.ok(!JSON.stringify(sql(`SELECT * FROM ${t}`)).toLowerCase().includes(SUBSCRIBER), t);
  }
  assert.ok(!w.log().toLowerCase().includes(SUBSCRIBER), "Worker log");
  assertWithinBudget(jobRuns(w, "mail.replies"), "mail.replies");
});
