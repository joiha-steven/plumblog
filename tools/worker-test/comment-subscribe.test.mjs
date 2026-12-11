// "Email me about replies" on the reader's comment form (#621 phase 3): the box shows only when the
// owner's switch and its conditions hold; a ticked box with a bad address refuses the comment; a good
// one leaves a pending row after the comment is stored, and any gate failure stores nothing without
// failing the comment. The address never shows on a page, in an API answer, a log line or a webhook.
// Real Worker over HTTP, local D1; siteverify is a local fake, and PLUMBLOG_TEST_MAIL_URL stands in
// for the Email binding (nothing is mailed here: the confirmation job is a later phase).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { after, before, test } from "node:test";

import { d1Sql, startWorker } from "./harness.mjs";

const POST = "/first-post";
const SITE_KEY = "1x00000000000000000000AA";
const ADDRESS = "reader.secret-7f3a@example.com";
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER_SESSION = randomBytes(32).toString("base64url");

let w, stub, n = 0;
const sql = (s) => d1Sql(w.state, s);
const setting = (key, json) => sql(`INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('${key}', '${json}', 0); UPDATE site SET content_version = content_version + 1`);
const unset = (key) => sql(`DELETE FROM settings WHERE key = '${key}'; UPDATE site SET content_version = content_version + 1`);
const subs = () => sql("SELECT comment_id, email, status, confirm_sent_at FROM comment_subscriptions ORDER BY id");
const comments = () => sql("SELECT count(*) n FROM comments")[0].n;
const owner = { cookie: `__Host-plumblog_session=${OWNER_SESSION}` };

/** Posts the form from its own address; returns the status and the Location (origin stripped). */
async function send(fields, ray) {
  n++;
  const res = await fetch(`${w.url}${POST}/comments`, {
    method: "POST",
    redirect: "manual",
    headers: { "content-type": "application/x-www-form-urlencoded", "cf-connecting-ip": `10.9.0.${n}`, ...(ray ? { "cf-ray": ray } : {}) },
    body: new URLSearchParams({ "cf-turnstile-response": "pass", name: "Reader", body: `Comment ${n}`, ...fields }).toString(),
  });
  await res.arrayBuffer();
  return { status: res.status, to: (res.headers.get("location") ?? "").replace(w.url, "") };
}
const pending = `${POST}?comment=pending#comments`;
const form = async () => (await (await fetch(`${w.url}${POST}`)).text()).split('<section class="comments"')[1] ?? "";

/** D1 calls of one post, from its `comments.subrequests` line (test builds). */
async function d1Calls(fields) {
  const ray = `sub-${randomBytes(8).toString("hex")}`;
  const mine = () => [...w.log().matchAll(new RegExp(`\\[req=${ray}\\] comments\\.subrequests counted=(\\d+)`, "g"))].map((m) => Number(m[1]));
  assert.equal((await send(fields, ray)).to, pending);
  for (let i = 0; i < 100 && !mine().length; i++) await new Promise((ok) => setTimeout(ok, 50));
  assert.equal(mine().length, 1);
  return mine()[0];
}

before(async () => {
  stub = createServer((req, res) => {
    let data = "";
    req.on("data", (d) => (data += d));
    req.on("end", () => {
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ success: new URLSearchParams(data).get("response") === "pass", hostname: "127.0.0.1", "error-codes": [] }));
    });
  });
  await new Promise((ok) => stub.listen(0, "127.0.0.1", ok));
  w = await startWorker({ vars: { TURNSTILE_SECRET: "stub", TURNSTILE_VERIFY_URL: `http://127.0.0.1:${stub.address().port}/verify`, PLUMBLOG_TEST_MAIL_URL: "http://127.0.0.1:9/mail" } });
  assert.equal((await fetch(`${w.url}/__seed`, { method: "POST" })).status, 200);
  sql(
    "INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'true', 0), " +
      `('origin', '"${w.url}"', 0), ('turnstile_site_key', '"${SITE_KEY}"', 0); ` +
      "UPDATE posts SET comments_enabled = 1 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1",
  );
  const ownerId = sql("SELECT id FROM users WHERE role = 'owner' ORDER BY id LIMIT 1")[0].id;
  sql(`INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER_SESSION)}', ${ownerId}, 0, ${Date.now() + 86_400_000})`);
});
after(async () => {
  await w?.stop();
  stub?.close();
});

test("the box is not on the form until every condition holds, then it is (and the page follows)", async () => {
  assert.doesNotMatch(await form(), /id="c_subscribe"/, "switch off");
  setting("mail_replies", "true");
  assert.doesNotMatch(await form(), /id="c_subscribe"/, "free plan");
  setting("cloudflare_plan", '"paid"');
  assert.doesNotMatch(await form(), /id="c_subscribe"/, "no sender address");
  setting("mail_from", '"blog@example.com"');
  const on = await form();
  assert.match(on, /<input type="checkbox" id="c_subscribe" name="subscribe" value="1">/);
  assert.match(on, /<input class="field" id="c_sub_email" name="sub_email" type="email" maxlength="254" autocomplete="email" aria-describedby="c_sub_hint">/);
  assert.doesNotMatch(on, /name="sub_email"[^>]*required/, "the address is optional without the box");
  setting("anonymity", "true");
  assert.doesNotMatch(await form(), /id="c_subscribe"/, "anonymity mode");
  unset("anonymity");
  assert.match(await form(), /id="c_subscribe"/);
});

test("a ticked box stores a pending row for the new comment; the comment posts as usual", async () => {
  const before = comments();
  assert.equal((await send({ subscribe: "1", sub_email: ` ${ADDRESS.toUpperCase()} ` })).to, pending);
  assert.equal(comments(), before + 1);
  const id = sql("SELECT max(id) id FROM comments")[0].id;
  assert.deepEqual(subs().at(-1), { comment_id: id, email: ADDRESS, status: "pending", confirm_sent_at: null }, "trimmed and lower-cased");
});

test("an address without the box, or a repeated field, stores nothing extra", async () => {
  const rows = subs().length;
  assert.equal((await send({ sub_email: "other@example.com" })).to, pending);
  assert.equal(subs().length, rows);
});

test("a ticked box with a bad address refuses the comment before anything is stored", async () => {
  for (const bad of ["", "nope", "a@b", "x@y.zz\r\nBcc: e@f.gh"]) {
    const before = [comments(), subs().length];
    const r = await send({ subscribe: "1", sub_email: bad });
    assert.equal(r.status, 303);
    assert.equal(r.to, `${POST}?comment=error&code=comments.form_invalid#comments`, JSON.stringify(bad));
    assert.deepEqual([comments(), subs().length], before);
    assert.doesNotMatch(r.to, /@/);
  }
});

test("gate off at post time (switch, plan, sender, anonymity): the comment posts, no row is kept", async () => {
  const flips = [
    () => unset("mail_replies"),
    () => setting("cloudflare_plan", '"free"'),
    () => unset("mail_from"),
    () => setting("anonymity", "true"),
  ];
  const restore = () => {
    setting("mail_replies", "true");
    setting("cloudflare_plan", '"paid"');
    setting("mail_from", '"blog@example.com"');
    unset("anonymity");
  };
  for (const flip of flips) {
    flip();
    const before = [comments(), subs().length];
    assert.equal((await send({ subscribe: "1", sub_email: "late@example.com" })).to, pending);
    assert.deepEqual([comments(), subs().length], [before[0] + 1, before[1]]);
    restore();
  }
});

test("a post without the box costs no extra D1 call; a ticked one costs two (gate read, insert)", async () => {
  const plain = await d1Calls({});
  const addressOnly = await d1Calls({ sub_email: "x@example.com" });
  const ticked = await d1Calls({ subscribe: "1", sub_email: "count@example.com" });
  assert.equal(addressOnly, plain);
  assert.equal(ticked, plain + 2);
});

test("deleting the comment deletes its subscription", async () => {
  assert.equal((await send({ subscribe: "1", sub_email: "gone@example.com" })).to, pending);
  const id = sql("SELECT max(id) id FROM comments")[0].id;
  sql(`DELETE FROM comments WHERE id = ${id}`);
  assert.equal(subs().filter((s) => s.email === "gone@example.com").length, 0);
});

test("the address is on no page, API answer, log line, system log or webhook row", async () => {
  sql("UPDATE comments SET status = 'approved'; UPDATE site SET content_version = content_version + 1");
  const paths = [POST, "/", "/feed.xml", "/sitemap.xml", "/api/v1/comments/queue?status=pending", "/api/v1/comments/queue", "/api/v1/comments/setup", "/api/v1/settings", "/api/v1/posts", "/api/v1/site"];
  for (const p of paths) {
    const text = await (await fetch(`${w.url}${p}`, { headers: owner })).text();
    assert.ok(!text.toLowerCase().includes(ADDRESS), p);
  }
  const ids = sql("SELECT comment_id FROM comment_subscriptions").map((r) => r.comment_id);
  for (const id of ids) {
    const text = await (await fetch(`${w.url}/api/v1/comments/${id}`, { headers: owner })).text();
    assert.ok(!text.toLowerCase().includes(ADDRESS), `comment ${id}`);
  }
  const tables = sql("SELECT name FROM sqlite_master WHERE type = 'table' AND name IN ('system_log', 'webhook_deliveries', 'comment_events', 'comments', 'commenters')").map((r) => r.name);
  for (const t of tables) assert.ok(!JSON.stringify(sql(`SELECT * FROM ${t}`)).toLowerCase().includes(ADDRESS), t);
  assert.ok(!w.log().toLowerCase().includes(ADDRESS), "Worker log");
  assert.ok(subs().some((s) => s.email === ADDRESS), "still stored where it belongs");
});
