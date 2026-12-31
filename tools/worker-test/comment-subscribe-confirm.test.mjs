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
import { PASSWORD_HASH, withProof } from "./owner-proof.mjs";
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
  fetch(`${w.url}/api/v1/settings/${key}`, { method: "PUT", headers: { "content-type": "application/json", origin: w.url, ...owner }, body: JSON.stringify(withProof(`/settings/${key}`, { value })) });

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
  // Turning anonymity on asks for the password.
  w.exec(`UPDATE users SET password_hash = ${PASSWORD_HASH} WHERE role = 'owner'`);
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

/** The CSP without its script-src, which lists the page's own inline-script hashes. */
const policyBase = (csp) => csp.split(";").map((d) => d.trim()).filter((d) => !d.startsWith("script-src")).join("; ");
/** A page with every copy of `token` taken out, to compare pages of different links. */
const strip = (html, token) => (token ? html.replaceAll(token, "") : html);
/** The confirm link's neutral page, kept to compare later ones with. */
let neutral;

test("GET of either link shows the theme's page with one POST button, and changes nothing", async () => {
  const l = links(mail);
  const reader = (await open("/no-such-page")).headers.get("content-security-policy");
  for (const p of [l.confirm, l.stop]) {
    const res = await open(p);
    assert.equal(res.status, 200);
    assert.equal(res.headers.get("cache-control"), "no-store");
    assert.equal(res.headers.get("x-robots-tag"), "noindex");
    assert.equal(res.headers.get("referrer-policy"), "no-referrer");
    assert.equal(res.headers.get("content-type"), "text/html; charset=utf-8");
    assert.equal(res.headers.get("set-cookie"), null);
    // The reader pages' policy (entry.mjs): no weaker than a 404's.
    const csp = res.headers.get("content-security-policy");
    assert.equal(policyBase(csp), policyBase(reader));
    assert.match(csp, /frame-ancestors 'none'/);
    assert.match(csp, /script-src 'self'/);
    assert.doesNotMatch(csp, /unsafe-inline|unsafe-eval/);
    const html = await res.text();
    assert.match(html, /<meta name="robots" content="noindex">/);
    assert.match(html, /<link rel="stylesheet"|<style/, "laid out by the theme");
    const posts = html.match(/<form\b[^>]*method="post"[^>]*>[\s\S]*?<\/form>/gi) ?? [];
    assert.equal(posts.length, 1, "one POST form");
    assert.ok(posts[0].startsWith(`<form method="post" action="${p}">`), posts[0]);
    assert.equal(posts[0].match(/<button\b/g).length, 1, "one button");
    assert.ok(!html.includes(ADDRESS), "never the address");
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
  const pages = { confirm: new Set(), unsubscribe: new Set() };
  for (const p of bad) {
    for (const method of ["GET", "POST"]) {
      const res = await open(p, { method });
      assert.equal(res.status, 200, `${method} ${p}`);
      assert.equal(res.headers.get("cache-control"), "no-store");
      assert.equal(res.headers.get("x-robots-tag"), "noindex");
      const html = await res.text();
      assert.ok(html.includes(GONE), `${method} ${p}`);
      assert.doesNotMatch(html, /<form\b[^>]*method="post"/i);
      assert.ok(!html.includes("someone.else@example.com") && !html.includes(ADDRESS));
      pages[p.includes("/confirm") ? "confirm" : "unsubscribe"].add(strip(html, p.split("t=")[1]));
    }
  }
  assert.equal(pages.confirm.size, 1, "one neutral page whatever went wrong");
  [neutral] = pages.confirm;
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

let second;
test("a confirmed address's next subscription is active at once and gets no mail", async () => {
  second = await subscribe(ADDRESS);
  assert.equal(row(second).status, "active");
  await fire();
  assert.equal(box.got.length, 1);
});

test("a second subscription while the first waits: no second mail, the one confirm link confirms both", async () => {
  const a = await subscribe("twice@example.com");
  await fire();
  const m = box.got.at(-1);
  assert.equal(m.to, "twice@example.com");
  const mails = box.got.length;
  const b = await subscribe("twice@example.com");
  await fire();
  await fire();
  assert.equal(box.got.length, mails, "within 24 hours: no second mail");
  assert.deepEqual([row(b).status, row(b).confirm_sent_at], ["pending", row(a).confirm_sent_at], "covered by the first mail");
  assert.equal((await press(links(m).confirm)).status, 200);
  assert.deepEqual([row(a).status, row(b).status], ["active", "active"]);
  assert.ok(!m.text.includes(`?t=${b}.`), "the mail names one row; the address is never in a link");
  sql("DELETE FROM comment_subscriptions WHERE email = 'twice@example.com'");
});

test("a row covered by an earlier mail is mailed again when the row that sent it goes (trash, expiry)", async () => {
  for (const how of ["trash", "expiry"]) {
    const email = `covered-${how}@example.com`;
    const a = await subscribe(email);
    await fire();
    const mails = box.got.length;
    const b = await subscribe(email);
    await fire();
    assert.equal(box.got.length, mails, "B is covered by A's mail");
    assert.equal(row(b).confirm_sent_at, row(a).confirm_sent_at);
    if (how === "trash") sql(`UPDATE comments SET status = 'trashed' WHERE id = ${row(a).comment_id}`);
    else sql(`UPDATE comment_subscriptions SET created_at = ${Date.now() - 8 * DAY} WHERE id = ${a}`);
    await fire();
    await fire();
    assert.equal(row(a), undefined, `${how}: A's row is gone`);
    assert.equal(box.got.length, mails + 1, `${how}: B gets a mail of its own`);
    const m = box.got.at(-1);
    assert.equal(m.to, email);
    assert.equal((await press(links(m).confirm)).status, 200);
    assert.equal(row(b).status, "active", `${how}: its link works`);
    sql(`DELETE FROM comment_subscriptions WHERE email = '${email}'`);
  }
});

test("a covered row going (trash) or an unsubscribe sends no second mail within the 24 hours", async () => {
  const email = "covered-gone@example.com";
  const a = await subscribe(email);
  await fire();
  const mails = box.got.length;
  const sentAt = row(a).confirm_sent_at;
  const b = await subscribe(email);
  await fire();
  assert.equal(row(b).confirm_sent_at, sentAt, "B is covered by A's mail");
  sql(`UPDATE comments SET status = 'trashed' WHERE id = ${row(b).comment_id}`);
  await fire();
  await fire();
  assert.equal(row(b), undefined, "B's row is gone");
  assert.equal(row(a).confirm_sent_at, sentAt, "A stays mailed");
  assert.equal(box.got.length, mails, "no second mail to the address");
  const c = await subscribe(email);
  await fire();
  assert.equal(row(c).confirm_sent_at, sentAt, "C is covered too");
  const un = await press(links(box.got.at(-1)).stop);
  assert.equal(un.status, 200);
  await fire();
  assert.equal(subs().filter((x) => x.email === email).length, 0);
  assert.equal(box.got.length, mails, "unsubscribe sends nothing");
});

test("unsubscribe deletes every row of the address, from the page or by one-click; then the link is neutral", async () => {
  const other = await subscribe("bystander@example.com");
  const res = await press(links(mail).stop);
  assert.equal(res.status, 200);
  assert.equal(row(first), undefined);
  assert.equal(row(second), undefined, "the address's other row too");
  assert.equal(subs().filter((s) => s.email === ADDRESS).length, 0);
  assert.ok(row(other), "another address is untouched");
  sql(`DELETE FROM comment_subscriptions WHERE id = ${other}`);
  assert.ok((await (await open(links(mail).stop)).text()).includes(GONE));
  // Another address gets its own confirmation; its one-click POST (RFC 8058) deletes the row.
  const next = await subscribe("one.click@example.com");
  await fire();
  const m = box.got.at(-1);
  assert.equal(m.to, "one.click@example.com");
  const oc = await press(links(m).stop, { headers: { "content-type": "application/x-www-form-urlencoded" }, body: "List-Unsubscribe=One-Click" });
  assert.equal(oc.status, 200);
  assert.equal(oc.headers.get("cache-control"), "no-store");
  assert.equal(await oc.text(), "", "no page: one-click never waits on the theme");
  assert.equal(row(next), undefined);
  const big = await press(links(m).stop, { body: "x".repeat(4096) });
  assert.equal(big.status, 413);
});

test("a spam or trashed comment's row is never mailed, nor one on a post that is not published", async () => {
  const mails = box.got.length;
  const spam = await subscribe("spam.row@example.com");
  sql(`UPDATE comments SET status = 'spam' WHERE id = ${row(spam).comment_id}`);
  assert.equal(row(spam), undefined, "the status change removes it");
  // A row that somehow survives on a trashed comment still waits unmailed.
  const ghost = await subscribe("ghost@example.com");
  const cid = row(ghost).comment_id;
  sql(`UPDATE comments SET status = 'trashed' WHERE id = ${cid}; INSERT INTO comment_subscriptions (comment_id, email, created_at) VALUES (${cid}, 'ghost@example.com', ${Date.now()})`);
  const draft = await subscribe("draft.post@example.com");
  sql("UPDATE posts SET status = 'draft' WHERE slug = 'first-post'");
  await fire();
  assert.equal(box.got.length, mails, "nothing mailed");
  assert.equal(row(draft).confirm_sent_at, null);
  sql("UPDATE posts SET status = 'published' WHERE slug = 'first-post'; DELETE FROM comment_subscriptions WHERE email = 'ghost@example.com'");
  await fire();
  assert.equal(box.got.at(-1).to, "draft.post@example.com", "published again: mailed");
  sql(`DELETE FROM comment_subscriptions WHERE id = ${draft}`);
});

test("unconfirmed rows go after 7 days; an expired confirm link is neutral", async () => {
  const sent = await subscribe("late.reader@example.com");
  await fire();
  const m = box.got.at(-1);
  sql(`UPDATE comment_subscriptions SET created_at = created_at - ${8 * DAY} WHERE id = ${sent}`);
  const expired = await (await open(links(m).confirm)).text();
  assert.equal(strip(expired, links(m).confirm.split("t=")[1]), neutral, "the same neutral page");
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
