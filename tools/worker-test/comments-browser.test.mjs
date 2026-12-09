// Trusted browsers through the real Worker and local D1 (issue #621, C2): the key cookie, who
// posts at once, blocked browsers, replies, and the 15-minute edit window. The Turnstile gate
// runs as in comments.test.mjs (a local siteverify fake); each case posts from its own fake
// address so the per-address limit of one never touches another.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { after, before, test } from "node:test";
import { d1Sql, startWorker } from "./harness.mjs";

const SITE_KEY = "1x00000000000000000000AA";
const POST = "/first-post";
const COOKIE = "__Host-pb_commenter";
const WINDOW_MS = 15 * 60 * 1000;

let worker, stub;
before(async () => {
  stub = createServer((req, res) => {
    req.resume();
    req.on("end", () => {
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ success: true, hostname: "127.0.0.1", "error-codes": [] }));
    });
  });
  await new Promise((ok) => stub.listen(0, "127.0.0.1", ok));
  worker = await startWorker({ vars: { TURNSTILE_SECRET: "stub-secret-value", TURNSTILE_VERIFY_URL: `http://127.0.0.1:${stub.address().port}/verify` } });
  const res = await fetch(`${worker.url}/__seed`, { method: "POST" });
  assert.equal(res.status, 200, await res.text());
  sql(
    "INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'true', 0), " +
      `('origin', '"${worker.url}"', 0), ('turnstile_site_key', '"${SITE_KEY}"', 0); ` +
      "UPDATE posts SET comments_enabled = 1 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1",
  );
});
after(async () => {
  await worker?.stop();
  stub?.close();
});

const sql = (command) => d1Sql(worker.state, command);
const sha = (key) => createHash("sha256").update(key).digest("hex");
const addresses = new Map();
const addressOf = (client) => {
  if (!addresses.has(client)) addresses.set(client, `10.9.0.${addresses.size + 1}`);
  return addresses.get(client);
};

/** One form post: the status, where it went, the key it set, and the Set-Cookie line. */
async function send(fields, { client = "default", key, slug = POST, token = "pass", origin = worker.url, fetchSite } = {}) {
  const body = new URLSearchParams({ ...(token === null ? {} : { "cf-turnstile-response": token }), ...fields }).toString();
  const res = await fetch(`${worker.url}${slug}/comments`, {
    method: "POST",
    redirect: "manual",
    headers: {
      "content-type": "application/x-www-form-urlencoded",
      "cf-connecting-ip": addressOf(client),
      ...(origin ? { origin } : {}),
      ...(fetchSite ? { "sec-fetch-site": fetchSite } : {}),
      ...(key ? { cookie: `${COOKIE}=${key}` } : {}),
    },
    body,
  });
  await res.arrayBuffer();
  const setCookie = res.headers.get("set-cookie");
  return {
    status: res.status,
    to: (res.headers.get("location") ?? "").replace(worker.url, "").replace(slug, POST),
    setCookie,
    key: setCookie?.match(new RegExp(`${COOKIE}=([0-9a-f]{64})`))?.[1],
  };
}
const to = (word) => `${POST}?comment=${word}#comments`;
const error = (code) => `${POST}?comment=error&code=${code}#comments`;
const row = (id) => sql(`SELECT * FROM comments WHERE id = ${id}`)[0];
const last = () => sql("SELECT * FROM comments ORDER BY id DESC LIMIT 1")[0];

/** A first-time browser that posted and was approved by hand: trusted from here on. */
async function trusted(client, name = "Ann") {
  const r = await send({ name, body: `first from ${client}` }, { client });
  const first = last();
  sql(`UPDATE comments SET status = 'approved' WHERE id = ${first.id}; UPDATE commenters SET status = 'trusted' WHERE id = ${first.commenter_id}`);
  return { key: r.key, first };
}

test("a new browser gets a key cookie, waits, and only the key's hash is stored", async () => {
  const r = await send({ name: "Newcomer", body: "hello" }, { client: "new" });
  console.log("first post:", r.status, r.to, r.setCookie);
  assert.equal(r.status, 303);
  assert.equal(r.to, to("pending"));
  assert.match(r.setCookie, new RegExp(`^${COOKIE}=[0-9a-f]{64}; `));
  for (const attr of ["Secure", "HttpOnly", "SameSite=Lax", "Path=/", "Max-Age=34560000"]) assert.ok(r.setCookie.includes(attr), `${attr} in ${r.setCookie}`);
  assert.ok(!/Domain=/i.test(r.setCookie), "a __Host- cookie has no Domain");
  const c = last();
  assert.equal(c.status, "pending");
  const [b] = sql(`SELECT * FROM commenters WHERE id = ${c.commenter_id}`);
  assert.equal(b.key_hash, sha(r.key));
  assert.equal(b.status, "new");
  assert.equal(b.name, "Newcomer");
  assert.ok(!JSON.stringify(sql("SELECT * FROM commenters")).includes(r.key), "the raw key is never stored");
});

test("a browser with its key is recognised: no new key, no second commenter row", async () => {
  const a = await send({ name: "Dee", body: "one" }, { client: "twice" });
  const before = sql("SELECT count(*) AS n FROM commenters")[0].n;
  const b = await send({ name: "Dee", body: "two" }, { client: "twice", key: a.key });
  assert.equal(b.to, to("pending"));
  assert.equal(b.key, a.key, "a known browser gets the same key back, not another one");
  assert.match(b.setCookie, /__Host-pb_has=1/, "and the flag the script reads");
  assert.equal(sql("SELECT count(*) AS n FROM commenters")[0].n, before);
});

test("a trusted browser's comment shows at once and the page cache refreshes", async () => {
  const { key } = await trusted("trusted");
  const r = await send({ name: "Ann", body: "straight onto the page" }, { client: "trusted", key });
  assert.equal(r.to, to("posted"));
  assert.equal(last().status, "approved");
  assert.ok((await (await fetch(`${worker.url}${POST}`)).text()).includes("straight onto the page"));
});

test("a blocked browser gets the same answer as a new one, stored as spam", async () => {
  const { key, first } = await trusted("blocked");
  sql(`UPDATE commenters SET status = 'blocked' WHERE id = ${first.commenter_id}`);
  const r = await send({ name: "Ann", body: "buy now" }, { client: "blocked", key });
  assert.equal(r.to, to("pending"), "no sign that it was blocked");
  assert.equal(last().status, "spam");
  assert.ok(!(await (await fetch(`${worker.url}${POST}`)).text()).includes("buy now"));
});

test("a reply keeps the thread root; a pending or foreign comment cannot be answered", async () => {
  const { key, first } = await trusted("replier");
  const reply = await send({ name: "Ann", body: "answering myself", reply_to: String(first.id) }, { client: "replier", key });
  assert.equal(reply.to, to("posted"));
  const r1 = last();
  assert.equal(r1.reply_to_id, first.id);
  assert.equal(r1.parent_id, first.id);
  const deep = await send({ name: "Ann", body: "a reply to a reply", reply_to: String(r1.id) }, { client: "replier", key });
  assert.equal(deep.to, to("posted"));
  const r2 = last();
  assert.equal(r2.parent_id, first.id, "one level deep: the root stays the thread");
  assert.equal(r2.reply_to_id, r1.id);
  // A comment that is not shown cannot be answered, and a missing one neither.
  await send({ name: "Waiter", body: "still waiting" }, { client: "waiter" });
  const waiting = last();
  const bad = await send({ name: "Ann", body: "x", reply_to: String(waiting.id) }, { client: "replier", key });
  assert.equal(bad.to, error("comments.form_invalid"));
  const ghost = await send({ name: "Ann", body: "x", reply_to: "999999" }, { client: "replier", key });
  assert.equal(ghost.to, error("comments.form_invalid"));
});

test("the author edits inside 15 minutes; after it, never; never someone else's", async () => {
  const { key, first } = await trusted("editor");
  const mine = await send({ name: "Ann", body: "typo here" }, { key });
  const c = last();
  // Every attempt with a valid token counts against its address (5 per window): one address each.
  let n = 0;
  const edit = (fields, opts) => send({ action: "edit", id: String(c.id), ...fields }, { ...opts, client: `editor-${n++}` });
  const ok = await edit({ body: "typo fixed" }, { key });
  assert.equal(ok.to, to("edited"));
  const e = row(c.id);
  assert.equal(e.body, "typo fixed");
  assert.equal(e.status, "approved", "the status stays");
  assert.ok(e.edited_at >= e.created_at);
  assert.ok(sql("SELECT body_html FROM comments WHERE id = " + c.id)[0].body_html.includes("typo fixed"));
  // Someone else's key, an unknown key, no key.
  const other = await trusted("other-person", "Bob");
  assert.equal((await edit({ body: "mine now" }, { key: other.key })).to, error("auth.forbidden"));
  assert.equal((await edit({ body: "mine now" }, { key: "a".repeat(64) })).to, error("auth.forbidden"));
  assert.equal((await edit({ body: "mine now" }, {})).to, error("auth.forbidden"));
  assert.equal(row(c.id).body, "typo fixed");
  // An empty edit keeps the text.
  assert.equal((await edit({ body: "   " }, { key })).to, error("comments.body_invalid"));
  // Past the window, from the first post and not from the edit.
  sql(`UPDATE comments SET created_at = ${Date.now() - WINDOW_MS - 60_000} WHERE id = ${c.id}`);
  assert.equal((await edit({ body: "too late" }, { key })).to, error("comments.closed"));
  assert.equal(row(c.id).body, "typo fixed");
  void mine; void first;
});

test("the author takes a comment down inside the window; it is trashed, not deleted", async () => {
  const { key } = await trusted("deleter");
  await send({ name: "Ann", body: "regret" }, { client: "deleter", key });
  const c = last();
  const other = await trusted("stranger", "Cy");
  assert.equal((await send({ action: "delete", id: String(c.id) }, { client: "stranger", key: other.key })).to, error("auth.forbidden"));
  assert.equal(row(c.id).status, "approved");
  const r = await send({ action: "delete", id: String(c.id) }, { client: "deleter", key });
  assert.equal(r.to, to("deleted"));
  assert.equal(row(c.id).status, "trashed");
  assert.ok(!(await (await fetch(`${worker.url}${POST}`)).text()).includes("regret"));
});

test("forgetting a browser drops the cookie and touches no row", async () => {
  const { key } = await trusted("forgetter");
  const before = sql("SELECT (SELECT count(*) FROM comments) AS c, (SELECT count(*) FROM commenters) AS b")[0];
  const r = await send({ action: "forget" }, { client: "forgetter", key });
  assert.equal(r.to, to("forgotten"));
  assert.match(r.setCookie, new RegExp(`^${COOKIE}=; Max-Age=0; Path=/; Secure; HttpOnly`));
  assert.deepEqual(sql("SELECT (SELECT count(*) FROM comments) AS c, (SELECT count(*) FROM commenters) AS b")[0], before);
});

test("a flood from one address is still rate limited", async () => {
  const seen = [];
  for (let i = 0; i < 7; i++) seen.push((await send({ name: "Flood", body: `n${i}` }, { client: "flood" })).to);
  assert.equal(seen.filter((t) => t === to("pending")).length, 5);
  assert.deepEqual(seen.slice(5), [error("comments.rate_limited"), error("comments.rate_limited")]);
});

const rows = () => sql("SELECT (SELECT count(*) FROM comments) AS c, (SELECT count(*) FROM commenters) AS b")[0];

test("an unknown action is refused, not read as a new comment", async () => {
  const before = rows();
  for (const action of ["promote", "EDIT", "reply", "drop"]) {
    const r = await send({ action, name: "Sly", body: "sneaking in" }, { client: `action-${action}` });
    assert.equal(r.to, error("comments.form_invalid"), action);
  }
  assert.deepEqual(rows(), before, "no comment, no commenter");
  // The known words still work: an empty or `post` action is a new comment.
  assert.equal((await send({ action: "post", name: "Ok", body: "fine" }, { client: "action-post" })).to, to("pending"));
});

test("a refused post leaves no commenter row, and the browser still gets its key", async () => {
  const before = rows();
  const r = await send({ name: "Lost", body: "x", reply_to: "999999" }, { client: "orphan" });
  assert.equal(r.to, error("comments.form_invalid"));
  assert.match(r.setCookie ?? "", new RegExp(`^${COOKIE}=[0-9a-f]{64}; `), "the key is set on a refusal too");
  assert.deepEqual(rows(), before, "no orphan commenter row");
  // The retry carries that key and is the same browser: still one row for it, and only now.
  const again = await send({ name: "Lost", body: "fixed" }, { client: "orphan2", key: r.key });
  assert.equal(again.to, to("pending"));
  assert.equal(again.key, r.key);
  assert.equal(rows().b, before.b + 1);
});

test("a comment is only changed through its own post's URL", async () => {
  sql("UPDATE posts SET comments_enabled = 1 WHERE slug = 'slow-mornings'; UPDATE site SET content_version = content_version + 1");
  const { key } = await trusted("crosspost");
  await send({ name: "Ann", body: "on the first post" }, { client: "crosspost", key });
  const c = last();
  for (const [i, action] of ["edit", "delete"].entries()) {
    const r = await send({ action, id: String(c.id), body: "moved" }, { client: `cross-${i}`, key, slug: "/slow-mornings" });
    assert.equal(r.to, error("auth.forbidden"), action);
  }
  assert.equal(row(c.id).body, "on the first post");
  assert.equal(row(c.id).status, "approved");
  // Its own post's URL still works.
  assert.equal((await send({ action: "edit", id: String(c.id), body: "edited at home" }, { client: "cross-home", key })).to, to("edited"));
});

test("a thread whose root is no longer shown takes no replies", async () => {
  const { key, first } = await trusted("rootless");
  await send({ name: "Ann", body: "a reply", reply_to: String(first.id) }, { client: "rootless", key });
  const reply = last();
  sql(`UPDATE comments SET status = 'trashed' WHERE id = ${first.id}`);
  const r = await send({ name: "Ann", body: "answering into the void", reply_to: String(reply.id) }, { client: "rootless-2", key });
  assert.equal(r.to, error("comments.form_invalid"));
  assert.equal(last().id, reply.id, "nothing was stored");
});

test("edit and delete need no Turnstile token, but the address limiter still counts them", async () => {
  const { key } = await trusted("no-widget");
  await send({ name: "Ann", body: "first draft" }, { client: "no-widget", key });
  const c = last();
  // No token field at all, and a token no browser could send: both are fine for the author.
  assert.equal((await send({ action: "edit", id: String(c.id), body: "second draft" }, { client: "nw-1", key, token: null })).to, to("edited"));
  assert.equal((await send({ action: "edit", id: String(c.id), body: "third draft" }, { client: "nw-2", key, token: "x" })).to, to("edited"));
  assert.equal(row(c.id).body, "third draft");
  // A new comment and a reply still need the token.
  assert.equal((await send({ name: "Ann", body: "no token" }, { client: "nw-3", key, token: null })).to, error("comments.check_failed"));
  // Forgetting a browser never needed one.
  assert.equal((await send({ action: "forget" }, { client: "nw-4", token: null })).to, to("forgotten"));
  // The limiter is the post limiter: the sixth attempt from one address is refused.
  const seen = [];
  for (let i = 0; i < 7; i++) seen.push((await send({ action: "edit", id: String(c.id), body: `e${i}` }, { client: "nw-flood", key, token: null })).to);
  assert.equal(seen.filter((t) => t === to("edited")).length, 5);
  assert.deepEqual(seen.slice(5), [error("comments.rate_limited"), error("comments.rate_limited")]);
  // A wrong key is refused before the limiter: it writes nothing.
  assert.equal((await send({ action: "delete", id: String(c.id) }, { client: "nw-5", key: "b".repeat(64), token: null })).to, error("auth.forbidden"));
  assert.equal((await send({ action: "delete", id: String(c.id) }, { client: "nw-6", key, token: null })).to, to("deleted"));
});

test("the post page shows a thread: replies nest under their root, a reply to a reply names who it answers", async () => {
  const { key, first } = await trusted("threader", "Thea");
  await send({ name: "Thea", body: "to the root", reply_to: String(first.id) }, { client: "threader", key });
  const one = last();
  await send({ name: "Thea", body: "to the reply", reply_to: String(one.id) }, { client: "threader", key });
  const two = last();
  // The owner's reply: the Author badge comes from author_user_id.
  sql(`UPDATE comments SET author_user_id = (SELECT id FROM users LIMIT 1), edited_at = ${Date.now()} WHERE id = ${one.id}`);
  sql("UPDATE site SET content_version = content_version + 1");
  const html = await (await fetch(`${worker.url}${POST}`)).text();
  // From this thread's root on: earlier tests left other threads on the page.
  const section = html.slice(html.indexOf(`id="c${first.id}"`));
  const at = (needle) => {
    const i = section.indexOf(needle);
    assert.ok(i >= 0, `${needle} is on the page`);
    return i;
  };
  assert.ok(at('class="comment-list replies"') < at(`id="c${one.id}"`));
  assert.ok(at(`id="c${one.id}"`) < at(`id="c${two.id}"`));
  assert.match(section, new RegExp(`<li class="comment is-owner is-reply" id="c${one.id}">`));
  assert.match(section, /<span class="badge">Author<\/span>/);
  assert.equal((section.match(/class="edited"/g) ?? []).length, 1);
  assert.match(section, /<p class="reply-to" dir="auto">@Thea<\/p>/, "a reply to a reply names its target");
  assert.equal((section.match(/class="reply" href="#comment_form"/g) ?? []).length >= 3, true);
  assert.match(section, /<form class="forget" action="\/first-post\/comments" method="post">/);
  // The forget form works with no script and no token, and clears the cookie.
  const gone = await send({ action: "forget" }, { client: "forgetter", token: null });
  assert.equal(gone.to, to("forgotten"));
  assert.match(gone.setCookie, /Max-Age=0/);
});

const limiterRows = () => sql("SELECT count(*) AS n FROM login_failures")[0].n;

test("a flood of junk keys on edit and delete writes no limiter row", async () => {
  const { key } = await trusted("junk-owner");
  await send({ name: "Ann", body: "mine" }, { client: "junk-owner", key });
  const c = last();
  const before = limiterRows();
  for (let i = 0; i < 12; i++) {
    const action = i % 2 ? "delete" : "edit";
    const r = await send({ action, id: String(c.id), body: "x" }, { client: "junk-flood", key: `${i}`.repeat(64).slice(0, 64), token: null });
    assert.equal(r.to, error("auth.forbidden"), action);
  }
  assert.equal(limiterRows(), before, "junk keys wrote 0 limiter rows");
  assert.equal(row(c.id).body, "mine");
  assert.equal(row(c.id).status, "approved");
});

test("without a token, another browser's real key, a closed window and a locked edit are each refused and change nothing", async () => {
  const { key } = await trusted("tokenless");
  await send({ name: "Ann", body: "original" }, { client: "tokenless", key });
  const c = last();
  const other = await trusted("tokenless-other", "Bob");
  const same = () => row(c.id);
  const unchanged = () => {
    assert.equal(same().body, "original");
    assert.equal(same().status, "approved");
    assert.equal(same().edited_at, null);
  };
  for (const action of ["edit", "delete"]) {
    assert.equal((await send({ action, id: String(c.id), body: "x" }, { client: `tl-a-${action}`, key: other.key, token: null })).to, error("auth.forbidden"), `other browser ${action}`);
    unchanged();
  }
  sql(`UPDATE comments SET edit_locked = 1 WHERE id = ${c.id}`);
  for (const action of ["edit", "delete"]) {
    assert.equal((await send({ action, id: String(c.id), body: "x" }, { client: `tl-b-${action}`, key, token: null })).to, error("comments.closed"), `locked ${action}`);
    unchanged();
  }
  sql(`UPDATE comments SET edit_locked = 0, created_at = ${Date.now() - WINDOW_MS - 60_000} WHERE id = ${c.id}`);
  for (const action of ["edit", "delete"]) {
    assert.equal((await send({ action, id: String(c.id), body: "x" }, { client: `tl-c-${action}`, key, token: null })).to, error("comments.closed"), `after the window ${action}`);
    unchanged();
  }
});

test("edit, delete and forget from another origin are refused and change nothing", async () => {
  const { key } = await trusted("csrf");
  await send({ name: "Ann", body: "keep me" }, { client: "csrf", key });
  const c = last();
  const before = sql("SELECT (SELECT count(*) FROM comments) AS c, (SELECT count(*) FROM commenters) AS b")[0];
  const attempts = [
    { origin: "https://evil.example" },
    { origin: "https://sub." + new URL(worker.url).host },
    // Exact match only: another port, the other scheme, a look-alike that starts with the origin.
    { origin: worker.url.replace(/:\d+$/, (m) => `:${Number(m.slice(1)) + 1}`) },
    // (The scheme is pinned in crates/worker/src/comments/origin_tests.rs: the dev proxy rewrites it here.)
    { origin: `${worker.url}.evil.example` },
    // `null` alone, or with a weaker Sec-Fetch-Site, is no proof.
    { origin: "null" },
    { origin: "null", fetchSite: "same-site" },
    { origin: "https://evil.example", fetchSite: "same-origin" },
    { origin: null, fetchSite: "cross-site" },
    { origin: null, fetchSite: "same-site" },
    { origin: null },
  ];
  let n = 0;
  for (const how of attempts) for (const action of ["edit", "delete", "forget"]) {
    const r = await send({ action, id: String(c.id), body: "hijacked" }, { client: `csrf-${n++}`, key, token: null, ...how });
    assert.equal(r.to, error("auth.forbidden"), `${action} ${JSON.stringify(how)}`);
    assert.equal(r.setCookie, null, "the cookie is not dropped");
  }
  assert.equal(row(c.id).body, "keep me");
  assert.equal(row(c.id).status, "approved");
  assert.deepEqual(sql("SELECT (SELECT count(*) FROM comments) AS c, (SELECT count(*) FROM commenters) AS b")[0], before);
  // The same request from this site, either way the browser marks it, goes through.
  assert.equal((await send({ action: "edit", id: String(c.id), body: "fine" }, { client: "csrf-ok-1", key, token: null })).to, to("edited"));
  // A page sent with no-referrer posts `Origin: null`; with same-origin that is the reader.
  assert.equal((await send({ action: "edit", id: String(c.id), body: "no referrer" }, { client: "csrf-ok-3", key, token: null, origin: "null", fetchSite: "same-origin" })).to, to("edited"));
  assert.equal((await send({ action: "edit", id: String(c.id), body: "fine too" }, { client: "csrf-ok-2", key, token: null, origin: null, fetchSite: "same-origin" })).to, to("edited"));
});
