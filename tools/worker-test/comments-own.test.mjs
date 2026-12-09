// The comments script's server side (issue #621, C3b): `GET <post>/comments/mine`, `POST
// <post>/comments/preview`, the JSON answer of the form, and the flag cookie. Real Worker, local D1.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { after, before, test } from "node:test";
import { d1Sql, startWorker } from "./harness.mjs";

const POST = "/first-post";
const COOKIE = "__Host-pb_commenter";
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
  assert.equal((await fetch(`${worker.url}/__seed`, { method: "POST" })).status, 200);
  sql(
    "INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'true', 0), " +
      `('origin', '"${worker.url}"', 0), ('turnstile_site_key', '"1x00000000000000000000AA"', 0); ` +
      "UPDATE posts SET comments_enabled = 1 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1",
  );
});
after(async () => {
  await worker?.stop();
  stub?.close();
});
const sql = (c) => d1Sql(worker.state, c);
const row = (id) => sql(`SELECT * FROM comments WHERE id = ${id}`)[0];
const addresses = new Map();
const addressOf = (client) => {
  if (!addresses.has(client)) addresses.set(client, `10.8.0.${addresses.size + 1}`);
  return addresses.get(client);
};

/** A form post as the script sends it (Accept: application/json). */
async function post(fields, { client = "c", key, json = true, slug = POST } = {}) {
  const res = await fetch(`${worker.url}${slug}/comments`, {
    method: "POST",
    redirect: "manual",
    headers: {
      "content-type": "application/x-www-form-urlencoded",
      "cf-connecting-ip": addressOf(client),
      origin: worker.url,
      ...(json ? { accept: "application/json" } : {}),
      ...(key ? { cookie: `${COOKIE}=${key}` } : {}),
    },
    body: new URLSearchParams({ "cf-turnstile-response": "pass", ...fields }).toString(),
  });
  const text = await res.text();
  return { res, status: res.status, body: json && text ? JSON.parse(text) : text, setCookie: res.headers.getSetCookie?.() ?? [] };
}
const mine = (key, { slug = POST, headers = {} } = {}) =>
  fetch(`${worker.url}${slug}/comments/mine`, { headers: { ...(key ? { cookie: `${COOKIE}=${key}` } : {}), ...headers } });
const preview = (body, { client = "p", origin = worker.url, fetchSite, type = "application/x-www-form-urlencoded", slug = POST } = {}) =>
  fetch(`${worker.url}${slug}/comments/preview`, {
    method: "POST",
    headers: { "content-type": type, "cf-connecting-ip": addressOf(client), ...(origin ? { origin } : {}), ...(fetchSite ? { "sec-fetch-site": fetchSite } : {}) },
    body: new URLSearchParams({ body }).toString(),
  });
const keyOf = (r) => r.setCookie.map((c) => c.match(new RegExp(`${COOKIE}=([0-9a-f]{64})`))?.[1]).find(Boolean);

test("the form answers JSON on request: the word, the cookies, no redirect", async () => {
  const r = await post({ name: "Ann", body: "first, as json" }, { client: "json-1" });
  assert.equal(r.status, 200);
  assert.deepEqual(r.body, { done: "pending" });
  assert.equal(r.res.headers.get("cache-control"), "no-store");
  assert.equal(r.res.headers.get("x-content-type-options"), "nosniff");
  assert.match(r.setCookie.join("\n"), new RegExp(`${COOKIE}=[0-9a-f]{64}; .*HttpOnly`));
  assert.match(r.setCookie.join("\n"), /__Host-pb_has=1; .*Secure/, "the flag cookie the script reads");
  assert.ok(!/__Host-pb_has=1[^\n]*HttpOnly/.test(r.setCookie.join("\n")), "the flag is readable by script");
  // A refusal is JSON with the code, in the same words as the redirect's.
  const bad = await post({ name: "Ann", body: "" }, { client: "json-2" });
  assert.equal(bad.status, 400);
  assert.deepEqual(bad.body, { code: "comments.body_invalid" });
  // No Accept: the plain form still gets its 303.
  const plain = await post({ name: "Ann", body: "plain" }, { client: "json-3", json: false });
  assert.equal(plain.status, 303);
  // Forget clears both cookies, as JSON too.
  const key = keyOf(r);
  const f = await post({ action: "forget" }, { client: "json-4", key });
  assert.deepEqual(f.body, { done: "forgotten" });
  assert.match(f.setCookie.join("\n"), /__Host-pb_has=; Max-Age=0/);
});

test("mine: the browser's own pending and approved comments, nothing of anyone else", async () => {
  const a = await post({ name: "Ann", body: "ann one" }, { client: "m-a" });
  const keyA = keyOf(a);
  const b = await post({ name: "Bob", body: "bob one" }, { client: "m-b" });
  const keyB = keyOf(b);
  const [first] = sql(`SELECT id FROM comments WHERE body = 'ann one'`);
  sql(`INSERT INTO comments (post_id, parent_id, author_name, body, body_html, status, created_at, commenter_id) SELECT post_id, NULL, 'Ann', 'ann spam', '<p>ann spam</p>', 'spam', ${Date.now()}, commenter_id FROM comments WHERE id = ${first.id}`);
  const res = await mine(keyA);
  assert.equal(res.status, 200);
  assert.match(res.headers.get("content-type"), /^application\/json/);
  assert.equal(res.headers.get("cache-control"), "no-store");
  assert.match(res.headers.get("vary") ?? "", /Cookie/i);
  assert.equal(res.headers.get("x-content-type-options"), "nosniff");
  assert.equal(res.headers.get("access-control-allow-origin"), null, "no CORS: another site cannot read it");
  const body = await res.json();
  assert.deepEqual(body.comments.map((c) => c.body), ["ann one"], "only this browser's, only pending or approved");
  const c = body.comments[0];
  assert.equal(c.status, "pending");
  assert.equal(c.html, "<p>ann one</p>\n");
  assert.ok(c.edit_until > Date.now(), "inside the window");
  // Nothing that identifies a browser or another person.
  const text = JSON.stringify(body);
  for (const secret of [keyA, keyB, createHash("sha256").update(keyA).digest("hex"), "10.8.0", "bob one"]) assert.ok(!text.includes(secret), `leaked ${secret}`);
  assert.deepEqual(Object.keys(c).sort(), ["author", "body", "created_at", "edit_until", "edited", "html", "id", "parent_id", "reply_to_id", "status"]);
  assert.deepEqual((await (await mine(keyB)).json()).comments.map((x) => x.body), ["bob one"]);
});

test("mine: no key, an unknown key, a blocked browser, a cross-site request, a non-post: 204 and nothing", async () => {
  const a = await post({ name: "Cy", body: "cy" }, { client: "m-c" });
  const key = keyOf(a);
  for (const [name, res] of [
    ["no key", await mine(undefined)],
    ["unknown key", await mine("c".repeat(64))],
    ["cross-site", await mine(key, { headers: { "sec-fetch-site": "cross-site" } })],
    ["no such post", await mine(key, { slug: "/no-such-post" })],
  ]) {
    assert.equal(res.status, 204, name);
    assert.equal(res.headers.get("cache-control"), "no-store", name);
    assert.equal(await res.text(), "", name);
  }
  sql(`UPDATE commenters SET status = 'blocked' WHERE key_hash = '${createHash("sha256").update(key).digest("hex")}'`);
  assert.equal((await mine(key)).status, 204, "a blocked browser is not told");
});

test("mine: a comment past the window or locked carries no edit_until; a closed post still returns it", async () => {
  const a = await post({ name: "Di", body: "di" }, { client: "m-d" });
  const key = keyOf(a);
  const id = sql("SELECT id FROM comments WHERE body = 'di'")[0].id;
  sql(`UPDATE comments SET created_at = ${Date.now() - 16 * 60_000} WHERE id = ${id}`);
  assert.equal((await (await mine(key)).json()).comments[0].edit_until, null);
  sql(`UPDATE comments SET created_at = ${Date.now()}, edit_locked = 1 WHERE id = ${id}`);
  assert.equal((await (await mine(key)).json()).comments[0].edit_until, null);
  sql("UPDATE posts SET comments_enabled = 0 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1");
  assert.equal((await mine(key)).status, 200, "the reader still sees their own pending comment");
  sql("UPDATE posts SET comments_enabled = 1 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1");
});

test("preview: the stored HTML, as JSON, never a page", async () => {
  const text = "Hello **world** and `code`\n\n- one\n- two\n\n<script>alert(1)</script> [x](https://example.com/a)";
  const res = await preview(text);
  assert.equal(res.status, 200);
  assert.match(res.headers.get("content-type"), /^application\/json/);
  assert.equal(res.headers.get("x-content-type-options"), "nosniff");
  assert.equal(res.headers.get("cache-control"), "no-store");
  assert.equal(res.headers.get("access-control-allow-origin"), null);
  const { html } = await res.json();
  assert.ok(!html.includes("<script"), "raw HTML is dropped");
  // The same input stored for real gives the same HTML.
  await post({ name: "Ed", body: text }, { client: "pv-store" });
  const stored = sql("SELECT body_html FROM comments ORDER BY id DESC LIMIT 1")[0].body_html;
  assert.equal(html, stored, "preview HTML == stored HTML");
  const before = sql("SELECT count(*) AS n FROM comments")[0].n;
  await preview("stores nothing");
  assert.equal(sql("SELECT count(*) AS n FROM comments")[0].n, before);
});

test("preview: refusals are JSON with a code and nothing is stored", async () => {
  const code = async (res) => (await res.json()).code;
  assert.equal(await code(await preview("")), "comments.body_invalid");
  assert.equal(await code(await preview("x".repeat(5001))), "comments.body_invalid");
  assert.equal(await code(await preview("[a](https://a.example) ".repeat(31))), "comments.too_many_links");
  assert.equal((await preview("hi", { origin: "https://evil.example" })).status, 403);
  assert.equal((await preview("hi", { origin: null, fetchSite: "cross-site" })).status, 403);
  assert.equal((await preview("hi", { origin: null })).status, 403);
  assert.equal((await preview("hi", { type: "text/html" })).status, 400);
  assert.equal((await preview("hi", { slug: "/no-such-post" })).status, 404);
  sql("UPDATE posts SET comments_enabled = 0 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1");
  assert.equal(await code(await preview("hi")), "comments.closed");
  sql("UPDATE posts SET comments_enabled = 1 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1");
});

test("preview: a flood from one address is capped, writes no row, and another address is unaffected", async () => {
  const limiter = () => sql("SELECT count(*) AS n FROM login_failures")[0].n;
  const rows = sql("SELECT count(*) AS n FROM comments")[0].n, before = limiter();
  const seen = [];
  for (let i = 0; i < 64; i++) seen.push((await preview(`draft ${i}`, { client: "pv-flood" })).status);
  assert.equal(seen.filter((s) => s === 200).length, 60);
  assert.deepEqual([...new Set(seen.slice(60))], [429]);
  assert.equal(limiter(), before, "the cap is in memory: no limiter row");
  assert.equal(sql("SELECT count(*) AS n FROM comments")[0].n, rows);
  assert.equal((await preview("other", { client: "pv-other" })).status, 200);
});

test("GET preview and POST mine are not routes", async () => {
  assert.equal((await fetch(`${worker.url}${POST}/comments/preview`)).status, 404);
  assert.notEqual((await fetch(`${worker.url}${POST}/comments/mine`, { method: "POST" })).status, 200);
});

test("only a post that takes comments carries the script; a closed post carries none and an open one exactly one", async () => {
  const open = await (await fetch(`${worker.url}${POST}`)).text();
  assert.equal(open.match(/<script>"use strict";/g)?.length, 1, "one inline script");
  assert.match(open, /<div class="comment-live" id="comment_live"/);
  sql("UPDATE posts SET comments_enabled = 0 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1");
  const closed = await (await fetch(`${worker.url}${POST}`)).text();
  sql("UPDATE posts SET comments_enabled = 1 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1");
  assert.ok(!closed.includes("plumTurnstile") && !closed.includes("comment_live") && !closed.includes("/comments/mine"), "nothing loaded on a closed post");
});

test("a browser that already holds a key gets the flag cookie (and its key again) with its next answer", async () => {
  const first = await post({ name: "Old", body: "from before the flag existed" }, { client: "flag-1" });
  const key = keyOf(first);
  assert.ok(key);
  const again = await post({ name: "Old", body: "a second one" }, { client: "flag-1", key });
  assert.equal(again.status, 200);
  assert.equal(keyOf(again), key, "the same key, with a fresh life");
  assert.match(again.setCookie.join("\n"), /__Host-pb_has=1; .*Secure/);
  const edit = await post({ action: "edit", id: sql(`SELECT id FROM comments WHERE body = 'a second one'`)[0].id, body: "edited" }, { client: "flag-1", key });
  assert.deepEqual(edit.body, { done: "edited" });
  assert.match(edit.setCookie.join("\n"), /__Host-pb_has=1/);
  const forget = await post({ action: "forget" }, { client: "flag-1", key });
  assert.match(forget.setCookie.join("\n"), /__Host-pb_has=; Max-Age=0/, "forget clears the flag with the key");
});

test("mine: an address is capped before D1 (120 per window), another address is unaffected", async () => {
  const ask = (ip) => fetch(`${worker.url}${POST}/comments/mine`, { headers: { cookie: `${COOKIE}=${"ab".repeat(32)}`, "cf-connecting-ip": ip } });
  let last;
  for (let i = 0; i < 121; i++) last = await ask("10.9.9.9");
  assert.equal(last.status, 429);
  assert.deepEqual(await last.json(), { code: "comments.rate_limited" });
  assert.equal(last.headers.get("cache-control"), "no-store");
  assert.equal((await ask("10.9.9.10")).status, 204);
});
