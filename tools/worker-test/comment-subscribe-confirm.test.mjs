// Reply subscriptions, confirm and unsubscribe (#621 phase 3): the cron mails one confirmation per
// pending row (site and post title, never the comment), at most one per address a day; GET of a link
// changes nothing, POST confirms or deletes; a bad link of any kind gets one neutral page; unconfirmed
// rows go after 7 days, on the off switch and with anonymity mode. Real Worker over HTTP, local D1;
// PLUMBLOG_TEST_MAIL_URL stands in for the Email binding, so the real binding call is NOT covered.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { after, before, test } from "node:test";

import { d1Sql, startWorker } from "./harness.mjs";
import { NORMAL, assertWithinBudget, cron, gate, gateRuns, jobRuns } from "./subreq.mjs";

const POST = "/first-post";
const ADDRESS = "reader.secret-91c2@example.com";
const BODY = "Private words 4d1e that only the page may show";
const DAY = 86_400_000;
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER_SESSION = randomBytes(32).toString("base64url");
const owner = { cookie: `__Host-plumblog_session=${OWNER_SESSION}` };

let w, stub, box, n = 0;
const sql = (s) => d1Sql(w.state, s);
const setting = (key, json) => sql(`INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('${key}', '${json}', 0); UPDATE site SET content_version = content_version + 1`);
const subs = () => sql("SELECT id, comment_id, email, status, confirm_sent_at, created_at FROM comment_subscriptions ORDER BY id");
const row = (id) => subs().find((s) => s.id === id);
const put = (key, value) =>
  fetch(`${w.url}/api/v1/settings/${key}`, { method: "PUT", headers: { "content-type": "application/json", origin: w.url, ...owner }, body: JSON.stringify({ value }) });

/** Posts a comment with the box ticked for `email`; returns the new subscription row's id. */
async function subscribe(email) {
  n++;
  const res = await fetch(`${w.url}${POST}/comments`, {
    method: "POST",
    redirect: "manual",
    headers: { "content-type": "application/x-www-form-urlencoded", "cf-connecting-ip": `10.8.0.${n}` },
    body: new URLSearchParams({ "cf-turnstile-response": "pass", name: "Reader", body: `${BODY} ${n}`, subscribe: "1", sub_email: email }).toString(),
  });
  await res.arrayBuffer();
  assert.equal(res.status, 303);
  return sql("SELECT max(id) id FROM comment_subscriptions")[0].id;
}

/** One normal cron run through the gate. */
async function fire() {
  const k = gateRuns(w).length + 1;
  await cron(w, NORMAL);
  return gate(w, k);
}

/** The two links of a mail, origin stripped. */
const links = (m) => ({
  confirm: m.text.match(/\/comments\/subscription\/confirm\?t=[0-9]+\.[0-9a-f]{64}/)[0],
  stop: m.text.match(/\/comments\/subscription\/unsubscribe\?t=[0-9]+\.[0-9a-f]{64}/)[0],
});
const open = (path, init = {}) => fetch(`${w.url}${path}`, init);
const press = (path, init = {}) => open(path, { method: "POST", ...init });
const GONE = "This link no longer works";

function mailbox() {
  const got = [];
  const server = createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      got.push(JSON.parse(body));
      res.writeHead(200).end("x");
    });
  });
  return new Promise((ok) => server.listen(0, "127.0.0.1", () => ok({ got, server, url: `http://127.0.0.1:${server.address().port}/mail` })));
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
  box = await mailbox();
  w = await startWorker({ vars: { TURNSTILE_SECRET: "stub", TURNSTILE_VERIFY_URL: `http://127.0.0.1:${stub.address().port}/verify`, PLUMBLOG_TEST_MAIL_URL: box.url } });
  assert.equal((await fetch(`${w.url}/__seed`, { method: "POST" })).status, 200);
  sql(
    "INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'true', 0), " +
      `('origin', '"${w.url}"', 0), ('turnstile_site_key', '"1x00000000000000000000AA"', 0), ('site_title', '"Plum Test Site"', 0), ` +
      `('mail_replies', 'true', 0), ('cloudflare_plan', '"paid"', 0), ('mail_from', '"blog@example.com"', 0); ` +
      "UPDATE posts SET comments_enabled = 1 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1",
  );
  const ownerId = sql("SELECT id FROM users WHERE role = 'owner' ORDER BY id LIMIT 1")[0].id;
  sql(`INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER_SESSION)}', ${ownerId}, 0, ${Date.now() + DAY})`);
});
after(async () => {
  await w?.stop();
  stub?.close();
  box?.server.closeAllConnections();
  box?.server.close();
});

let first, mail;

test("the cron mails one confirmation: site and post title, both links and headers, no comment text", async () => {
  first = await subscribe(ADDRESS);
  assert.equal(row(first).confirm_sent_at, null);
  const g = await fire();
  assert.match(g.why, /comments/, "the gate wakes for an unsent row");
  assert.equal(box.got.length, 1);
  mail = box.got[0];
  const title = sql("SELECT title FROM posts WHERE slug = 'first-post'")[0].title;
  assert.equal(mail.to, ADDRESS);
  assert.equal(mail.from, "blog@example.com");
  assert.match(mail.subject, /Plum Test Site/);
  assert.ok(mail.subject.includes(title) && mail.text.includes(title), "post title");
  assert.ok(!mail.text.includes("Private words") && !mail.subject.includes("Private words"), "never the comment");
  const l = links(mail);
  assert.ok(mail.text.includes(`${w.url}${l.confirm}`) && mail.text.includes(`${w.url}${l.stop}`));
  assert.deepEqual(mail.headers, { "List-Unsubscribe": `<${w.url}${l.stop}>`, "List-Unsubscribe-Post": "List-Unsubscribe=One-Click" });
  assert.ok(row(first).confirm_sent_at > 0);
  await fire();
  assert.equal(box.got.length, 1, "sent once");
});

test("GET of either link shows a button and changes nothing", async () => {
  const l = links(mail);
  for (const p of [l.confirm, l.stop]) {
    const res = await open(p);
    assert.equal(res.status, 200);
    assert.equal(res.headers.get("cache-control"), "no-store");
    assert.equal(res.headers.get("x-robots-tag"), "noindex");
    assert.equal(res.headers.get("referrer-policy"), "no-referrer");
    assert.equal(res.headers.get("content-type"), "text/html; charset=utf-8");
    assert.match(res.headers.get("content-security-policy"), /^default-src 'none'; style-src 'unsafe-inline'; form-action 'self'/);
    assert.equal(res.headers.get("set-cookie"), null);
    const html = await res.text();
    assert.ok(html.includes(`<form method="post" action="${p}">`), html);
    assert.doesNotMatch(html, /<script|https?:\/\//);
  }
  assert.equal(row(first).status, "pending");
});

test("a tampered, other-row, wrong-kind or junk link gets the neutral page and changes nothing", async () => {
  const other = await subscribe("someone.else@example.com");
  const l = links(mail);
  const t = l.confirm.split("t=")[1];
  const [id, mac] = t.split(".");
  const flip = `${mac.slice(0, -1)}${mac.at(-1) === "0" ? "1" : "0"}`;
  const bad = [
    `/comments/subscription/confirm?t=${id}.${flip}`,
    `/comments/subscription/confirm?t=${other}.${mac}`,
    `/comments/subscription/unsubscribe?t=${t}`,
    "/comments/subscription/confirm?t=junk",
    "/comments/subscription/confirm",
    `/comments/subscription/confirm?t=999999.${mac}`,
  ];
  const before = JSON.stringify(subs());
  const pages = new Set();
  for (const p of bad) {
    for (const method of ["GET", "POST"]) {
      const res = await open(p, { method });
      assert.equal(res.status, 200, `${method} ${p}`);
      const html = await res.text();
      assert.ok(html.includes(GONE), `${method} ${p}`);
      assert.doesNotMatch(html, /<form/);
      if (p.includes("/confirm")) pages.add(html);
    }
  }
  assert.equal(pages.size, 1, "one neutral page whatever went wrong");
  assert.equal(JSON.stringify(subs()), before);
  sql(`DELETE FROM comment_subscriptions WHERE id = ${other}`);
});

test("POST confirm makes the row active, and again is harmless", async () => {
  const l = links(mail);
  for (let i = 0; i < 2; i++) {
    const res = await press(l.confirm);
    assert.equal(res.status, 200);
    assert.match(await res.text(), /Done\./);
    assert.equal(row(first).status, "active");
  }
});

test("a second subscription for the same address within 24 hours gets no mail and its row goes", async () => {
  const second = await subscribe(ADDRESS);
  await fire();
  assert.equal(box.got.length, 1);
  assert.equal(row(second), undefined);
});

test("unsubscribe deletes the row, from the page or by one-click; then the link is neutral", async () => {
  const res = await press(links(mail).stop);
  assert.equal(res.status, 200);
  assert.equal(row(first), undefined);
  assert.ok((await (await open(links(mail).stop)).text()).includes(GONE));
  // Another address gets its own confirmation; its one-click POST (RFC 8058) deletes the row.
  const next = await subscribe("one.click@example.com");
  await fire();
  const m = box.got.at(-1);
  assert.equal(m.to, "one.click@example.com");
  const oc = await press(links(m).stop, { headers: { "content-type": "application/x-www-form-urlencoded" }, body: "List-Unsubscribe=One-Click" });
  assert.equal(oc.status, 200);
  assert.equal(row(next), undefined);
  const big = await press(links(m).stop, { body: "x".repeat(4096) });
  assert.equal(big.status, 413);
});

test("unconfirmed rows go after 7 days; an expired confirm link is neutral", async () => {
  const sent = await subscribe("late.reader@example.com");
  await fire();
  const m = box.got.at(-1);
  sql(`UPDATE comment_subscriptions SET created_at = created_at - ${8 * DAY} WHERE id = ${sent}`);
  assert.ok((await (await open(links(m).confirm)).text()).includes(GONE));
  const unsent = await subscribe("never.mailed@example.com");
  sql(`UPDATE comment_subscriptions SET created_at = created_at - ${8 * DAY} WHERE id = ${unsent}`);
  const mails = box.got.length;
  const g = await fire();
  assert.match(g.why, /comments/, "the gate wakes for an expired row even with nothing to send");
  assert.equal(row(sent), undefined);
  assert.equal(row(unsent), undefined);
  assert.equal(box.got.length, mails, "an expired row is never mailed");
});

test("the switch off stops sending at once and deletes pending rows; anonymity deletes all", async () => {
  const mails = box.got.length;
  setting("mail_replies", "false");
  const waiting = await subscribe("off.switch@example.com");
  assert.equal(row(waiting), undefined, "nothing is stored while off");
  setting("mail_replies", "true");
  const pending = await subscribe("racing@example.com");
  setting("mail_replies", "false");
  await fire();
  assert.equal(box.got.length, mails, "the job checks the switch before it sends");
  setting("mail_replies", "true");
  assert.equal((await put("mail_replies", false)).status, 204);
  assert.equal(row(pending), undefined, "the off switch deleted the pending row");
  assert.equal((await put("mail_replies", true)).status, 204);
  const active = await subscribe("kept@example.com");
  sql(`UPDATE comment_subscriptions SET status = 'active', confirm_sent_at = 1 WHERE id = ${active}`);
  assert.equal((await put("anonymity", true)).status, 204);
  assert.deepEqual(subs(), []);
  assert.equal((await put("anonymity", false)).status, 204);
});

test("deleting the comment deletes its subscription", async () => {
  // Anonymity mode deleted the sender address too.
  setting("mail_from", '"blog@example.com"');
  assert.equal((await put("mail_replies", true)).status, 204);
  const id = await subscribe("cascade@example.com");
  sql(`DELETE FROM comments WHERE id = ${row(id).comment_id}`);
  assert.equal(row(id), undefined);
});

test("the address is on no page, API answer, system log, webhook row or log line; the budget holds", async () => {
  await subscribe(ADDRESS);
  sql("UPDATE comments SET status = 'approved'; UPDATE site SET content_version = content_version + 1");
  const paths = [POST, "/", "/feed.xml", "/sitemap.xml", "/api/v1/comments/queue", "/api/v1/comments/setup", "/api/v1/settings", "/api/v1/posts", "/api/v1/site", "/api/v1/syslog"];
  for (const p of paths) {
    const text = await (await fetch(`${w.url}${p}`, { headers: owner })).text();
    assert.ok(!text.toLowerCase().includes(ADDRESS), p);
  }
  for (const t of ["system_log", "webhook_deliveries", "comment_events", "comments", "commenters"]) {
    assert.ok(!JSON.stringify(sql(`SELECT * FROM ${t}`)).toLowerCase().includes(ADDRESS), t);
  }
  assert.ok(!w.log().toLowerCase().includes(ADDRESS), "Worker log");
  assertWithinBudget(jobRuns(w, "mail.subscriptions"), "mail.subscriptions");
});
