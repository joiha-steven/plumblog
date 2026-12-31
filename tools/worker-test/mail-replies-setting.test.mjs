// The owner's switch for readers' reply subscriptions (`mail_replies`, #621 phase 3): session-only,
// refused while anonymity mode is on, on the free plan or without a sender address; switching it off
// deletes the unconfirmed subscriptions, turning anonymity on deletes them all. Real Worker over
// HTTP, local D1; the subscription rows are written straight to D1 (the reader form is a later phase).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, describe, test } from "node:test";

import { seedSample, startWorker } from "./harness.mjs";
import { PASSWORD_HASH, withProof } from "./owner-proof.mjs";

const sha = (s) => createHash("sha256").update(s).digest("hex");
const T = Date.now();
const OWNER_SESSION = randomBytes(32).toString("base64url");
const OWNER_TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const WRITER_SESSION = randomBytes(32).toString("base64url");

describe("mail_replies setting", () => {
  let w;
  let post;
  const owner = { cookie: OWNER_SESSION };
  const auth = (as) => (as.cookie ? { cookie: `__Host-plumblog_session=${as.cookie}` } : { authorization: `Bearer ${as.bearer}` });
  const put = (key, value, as = owner) =>
    fetch(`${w.url}/api/v1/settings/${key}`, { method: "PUT", headers: { "content-type": "application/json", origin: w.url, ...auth(as) }, body: JSON.stringify(withProof(`/settings/${key}`, { value })) });
  const del = (key) => fetch(`${w.url}/api/v1/settings/${key}`, { method: "DELETE", headers: { origin: w.url, ...auth(owner) } });
  const replies = async () => (await (await fetch(`${w.url}/api/v1/comments/setup`, { headers: auth(owner) })).json()).replies;
  const stored = () => w.query("SELECT value_json v FROM settings WHERE key = 'mail_replies'")[0]?.v;
  const setPlan = (plan) => w.exec(`INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('cloudflare_plan', '"${plan}"', 0)`);
  /** One comment with a subscription in `status`; returns the comment id. */
  const subscribed = (status, email) => {
    w.exec(`INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) VALUES (${post.id}, 'R', 'b', '<p>b</p>', 'approved', ${Date.now()})`);
    const id = w.query("SELECT max(id) id FROM comments")[0].id;
    w.exec(`INSERT INTO comment_subscriptions (comment_id, email, status, created_at) VALUES (${id}, '${email}', '${status}', ${Date.now()})`);
    return id;
  };
  const subs = () => w.query("SELECT status, email FROM comment_subscriptions ORDER BY id");

  before(async () => {
    w = await startWorker({ vars: { PLUMBLOG_TEST_MAIL_URL: "http://127.0.0.1:9/mail" } });
    await seedSample(w);
    w.exec(`INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('origin', '"${w.url}"', 0)`);
    const ownerId = w.query("SELECT id FROM users WHERE role = 'owner' ORDER BY id LIMIT 1")[0].id;
    w.exec(`INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER_SESSION)}', ${ownerId}, ${T}, ${T + 86_400_000})`);
    w.exec(`INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (11, ${ownerId}, 'boss', '${sha(OWNER_TOKEN)}', 'owner', ${T}, NULL, NULL)`);
    w.exec(`UPDATE users SET password_hash = ${PASSWORD_HASH} WHERE role = 'owner'`);
    w.exec(`INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (77, 'wr', 'wr', 'Writer', 'writer', 'x', NULL, ${T}, ${T})`);
    w.exec(`INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(WRITER_SESSION)}', 77, ${T}, ${T + 86_400_000})`);
    post = w.query("SELECT id FROM posts WHERE status = 'published' ORDER BY id LIMIT 1")[0];
  });
  after(async () => {
    await w?.stop();
  });

  test("an owner token, a writer and a non-bool are refused; nothing is stored", async () => {
    const byToken = await put("mail_replies", true, { bearer: OWNER_TOKEN });
    assert.equal(byToken.status, 403);
    assert.equal((await byToken.json()).error, "auth.forbidden");
    assert.equal((await put("mail_replies", false, { cookie: WRITER_SESSION })).status, 403, "a writer");
    for (const bad of ["true", 1, null, "yes"]) assert.equal((await put("mail_replies", bad)).status, 400, JSON.stringify(bad));
    assert.equal(stored(), undefined);
  });

  test("the free plan (or no plan said) refuses it with its own code", async () => {
    assert.equal(await replies(), "plan");
    const r = await put("mail_replies", true);
    const body = await r.text();
    assert.equal(r.status, 409, body);
    assert.equal(JSON.parse(body).error, "settings.paid_plan_required");
    setPlan("free");
    assert.equal((await put("mail_replies", true)).status, 409);
    assert.equal(stored(), undefined);
    assert.equal((await put("mail_replies", false)).status, 204, "off is always allowed");
  });

  test("paid without a sender address: refused until mail_from is stored, then it goes on", async () => {
    setPlan("paid");
    assert.equal(await replies(), "address");
    assert.equal((await put("mail_replies", true)).status, 400);
    assert.equal((await put("mail_from", "blog@example.com")).status, 204);
    assert.equal(await replies(), "off");
    assert.equal((await put("mail_replies", true)).status, 204);
    assert.equal(stored(), "true");
    assert.equal(await replies(), "on");
    setPlan("free");
    assert.equal(await replies(), "plan", "a plan change later shows, the switch stays on");
    setPlan("paid");
  });

  test("switching off deletes the unconfirmed rows only; deleting the key does the same", async () => {
    subscribed("pending", "p1@example.com");
    subscribed("active", "a1@example.com");
    assert.equal((await put("mail_replies", false)).status, 204);
    assert.deepEqual(subs().map((s) => s.status), ["active"]);
    assert.equal(await replies(), "off");
    assert.equal((await put("mail_replies", true)).status, 204);
    subscribed("pending", "p2@example.com");
    assert.equal((await del("mail_replies")).status, 204);
    assert.deepEqual(subs().map((s) => s.email), ["a1@example.com"]);
  });

  test("deleting a comment deletes its subscription", async () => {
    const id = subscribed("active", "gone@example.com");
    w.exec(`DELETE FROM comments WHERE id = ${id}`);
    assert.equal(subs().filter((s) => s.email === "gone@example.com").length, 0);
  });

  test("anonymity on deletes every subscription and the switch, and refuses it", async () => {
    assert.equal((await put("mail_replies", true)).status, 204);
    subscribed("pending", "p3@example.com");
    assert.ok(subs().length >= 2);
    assert.equal((await put("anonymity", true)).status, 204);
    assert.equal(subs().length, 0, "no reader address left");
    assert.equal(stored(), undefined, "switch forgotten");
    assert.equal(await replies(), "anonymity");
    const r = await put("mail_replies", true);
    assert.equal(r.status, 409);
    assert.equal((await r.json()).error, "settings.anonymity_on");
  });
});
