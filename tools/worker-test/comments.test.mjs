// Reader comments through the real Worker and local D1 (issue #17): the form post, its
// refusals, moderation and the page cache. The production gate runs as is: Turnstile is set
// up (site key setting + TURNSTILE_SECRET) and siteverify is a local fake that decides by the
// token's text. Each "client" posts from its own fake address (CF-Connecting-IP), so the
// per-address limit of one test never touches another.
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { after, before, test } from "node:test";
import { d1Sql, startWorker } from "./harness.mjs";

const TOKEN = "pass";
const SITE_KEY = "1x00000000000000000000AA";
const LIMIT = 5; // COMMENTS_PER_WINDOW in crates/worker/src/api/limit.rs
const POST = "/first-post";

let worker, noSecret, stub;
/** Every siteverify request the fake received, as form fields. */
const verifyCalls = [];

before(async () => {
  // Like Cloudflare, `hostname` is where the widget was solved.
  stub = createServer((req, res) => {
    let data = "";
    req.on("data", (d) => (data += d));
    req.on("end", () => {
      const form = new URLSearchParams(data);
      verifyCalls.push(form);
      const token = form.get("response");
      if (token === "reset") return req.socket.destroy();
      if (token === "http500") {
        res.statusCode = 500;
        return res.end("boom");
      }
      if (token === "garbage") return res.end("<html>not json");
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ success: token === "pass" || token === "elsewhere", hostname: token === "elsewhere" ? "evil.example" : "127.0.0.1", "error-codes": [] }));
    });
  });
  await new Promise((ok) => stub.listen(0, "127.0.0.1", ok));
  const vars = { TURNSTILE_SECRET: "stub-secret-value", TURNSTILE_VERIFY_URL: `http://127.0.0.1:${stub.address().port}/verify` };
  worker = await startWorker({ vars });
  noSecret = await startWorker({ vars: { TURNSTILE_VERIFY_URL: vars.TURNSTILE_VERIFY_URL } });
  for (const w of [worker, noSecret]) {
    const res = await fetch(`${w.url}/__seed`, { method: "POST" });
    assert.equal(res.status, 200, await res.text());
    sql(
      "INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'true', 0), " +
        `('origin', '"${w.url}"', 0), ('turnstile_site_key', '"${SITE_KEY}"', 0); ` +
        "UPDATE posts SET comments_enabled = 1 WHERE slug = 'first-post'; UPDATE site SET content_version = content_version + 1",
      w,
    );
  }
  // Site switch on (above); first-post open, slow-mornings off, why-small-tools a draft with
  // its own switch on. Raw SQL skips the store, so the content version is bumped by hand.
  sql(
    "UPDATE posts SET comments_enabled = 1 WHERE slug = 'why-small-tools'; " +
      "UPDATE posts SET status = 'draft', published_at = NULL WHERE slug = 'why-small-tools'; " +
      "UPDATE site SET content_version = content_version + 1",
  );
});
after(async () => {
  await Promise.all([worker?.stop(), noSecret?.stop()]);
  stub?.close();
});

function sql(command, w = worker) {
  return d1Sql(w.state, command);
}
const count = () => sql("SELECT count(*) AS n FROM comments")[0].n;
/** Everything a refused post must leave alone: comment rows, system log rows, content version. */
const snapshot = (w = worker) =>
  sql(
    "SELECT (SELECT count(*) FROM comments) AS comments, (SELECT count(*) FROM system_log) AS log, " +
      "(SELECT content_version FROM site WHERE id = 1) AS version",
    w,
  )[0];
const bump = () => sql("UPDATE site SET content_version = content_version + 1");

/** Posts the form; returns the status and the Location path (origin stripped). */
const addresses = new Map();
const addressOf = (client) => {
  if (!addresses.has(client)) addresses.set(client, `10.7.${Math.floor(addresses.size / 250)}.${(addresses.size % 250) + 1}`);
  return addresses.get(client);
};
async function send(fields, { client = "default", slug = POST, type, raw, ray, w = worker } = {}) {
  const body = raw ?? new URLSearchParams({ "cf-turnstile-response": TOKEN, ...fields }).toString();
  const res = await fetch(`${w.url}${slug}/comments`, {
    method: "POST",
    redirect: "manual",
    headers: { "content-type": type ?? "application/x-www-form-urlencoded", "cf-connecting-ip": addressOf(client), ...(ray ? { "cf-ray": ray } : {}) },
    body,
  });
  const loc = res.headers.get("location") ?? "";
  await res.arrayBuffer();
  return { status: res.status, to: loc.replace(w.url, "") };
}
const pending = `${POST}?comment=pending#comments`;
const refused = (code) => `${POST}?comment=error&code=${code}#comments`;

/** A refused post: the given code, no row written. */
async function refusedWith(code, fields, opts) {
  const w = opts?.w ?? worker;
  const before = snapshot(w);
  const r = await send(fields, opts);
  console.log(`refused ${code}:`, r.status, r.to);
  assert.equal(r.status, 303);
  assert.equal(r.to, opts?.slug ? r.to : refused(code));
  assert.ok(r.to.endsWith(`?comment=error&code=${code}#comments`), r.to);
  assert.deepEqual(snapshot(w), before, `${code}: no comment, no system log entry, same content version`);
}

const get = (path) => fetch(`${worker.url}${path}`);
const commentsOf = (html) => html.split('<section class="comments"')[1]?.split("</section>")[0] ?? "";

test("no-JS form markup is on an open post", async () => {
  const html = await (await get(POST)).text();
  const section = commentsOf(html);
  assert.match(section, /<form class="comment-form" action="\/first-post\/comments" method="post" data-turnstile="1x00000000000000000000AA"/);
  assert.match(section, /name="name" required maxlength="60"/);
  assert.match(section, /name="body" required rows="5" maxlength="5000"/);
  assert.match(section, /class="hint nojs">Sending a comment needs JavaScript/);
  assert.match(section, /No comments yet\./);
});

test("a comment is stored pending, hidden, and shown once approved (cache refreshes)", async () => {
  const name = "Reader One";
  const text = "Hello from **the** happy path";
  const r = await send({ name, body: text }, { client: "happy" });
  console.log("happy path:", r.status, r.to);
  assert.deepEqual(r, { status: 303, to: pending });
  const [row] = sql("SELECT id, post_id, parent_id, author_name, body, status FROM comments ORDER BY id DESC LIMIT 1");
  console.log("stored row:", JSON.stringify(row));
  assert.equal(row.status, "pending");
  assert.equal(row.parent_id, null);
  assert.equal(row.author_name, name);
  assert.equal(row.body, text);
  const [{ body_html }] = sql(`SELECT body_html FROM comments WHERE id = ${row.id}`);
  console.log("stored body_html:", JSON.stringify(body_html));
  assert.equal(body_html, "<p>Hello from <strong>the</strong> happy path</p>\n", "HTML rendered once, at submit");
  const log = sql("SELECT kind, actor_id, detail FROM system_log WHERE kind = 'comment.created'");
  console.log("system_log:", JSON.stringify(log));
  assert.equal(log.length, 1);
  assert.equal(log[0].detail, `\npost\t${row.post_id}\ncomment\t${row.id}`);

  const first = await get(POST);
  assert.ok(!(await first.text()).includes("happy path"), "pending is not shown");
  assert.equal((await get(POST)).headers.get("x-plumblog-cache"), "hit", "page cached while pending");

  const mod = await fetch(`${worker.url}/__moderate?id=${row.id}&action=approved&role=writer&user=1`, { method: "POST" });
  assert.equal(mod.status, 200, await mod.text());
  const after = await get(POST);
  console.log("after approve:", after.headers.get("x-plumblog-cache"), after.headers.get("etag"));
  assert.equal(after.headers.get("x-plumblog-cache"), "miss", "new content version, new key");
  assert.notEqual(after.headers.get("etag"), first.headers.get("etag"));
  const section = commentsOf(await after.text());
  assert.match(section, new RegExp(`<li class="comment" id="c${row.id}">`));
  assert.match(section, /<b dir="auto">Reader One<\/b>/);
  assert.match(section, /<p>Hello from <strong>the<\/strong> happy path<\/p>/);
  const modLog = sql("SELECT actor_id, detail FROM system_log WHERE kind = 'comment.moderated'");
  console.log("moderation log:", JSON.stringify(modLog));
  assert.deepEqual(modLog, [{ actor_id: 1, detail: `\ncomment\t${row.id}\npost\t${row.post_id}\nstatus\tapproved` }]);
});

test("moderation needs a role", async () => {
  const [row] = sql("SELECT id FROM comments LIMIT 1");
  const res = await fetch(`${worker.url}/__moderate?id=${row.id}&action=spam`, { method: "POST" });
  assert.equal(res.status, 403);
  assert.equal(await res.text(), "auth.unauthenticated");
});

test("?comment= pages are the cached page: same bytes, same cache headers", async () => {
  await get(POST);
  const plain = await get(POST);
  assert.equal(plain.headers.get("x-plumblog-cache"), "hit");
  const want = await plain.text();
  const heads = (r) => ["cache-control", "etag", "content-type", "x-plumblog-cache"].map((h) => r.headers.get(h));
  for (const q of ["comment=pending", "comment=error&code=x", "comment=error&code=%3Cscript%3Ealert(1)%3C%2Fscript%3E"]) {
    const res = await get(`${POST}?${q}`);
    assert.equal(res.status, 200);
    assert.deepEqual(heads(res), heads(plain), q);
    const html = await res.text();
    assert.equal(html, want, `${q}: same bytes`);
    assert.ok(!html.includes("<script>alert") && !html.includes("&lt;script"), q);
  }
  console.log("?comment= headers:", JSON.stringify(heads(plain)));
  // The theme JS reads these lines; the page itself carries no notice.
  assert.match(commentsOf(want), /<template id="comment_notices">/);
  assert.match(commentsOf(want), /<p data-code="comments.rate_limited">Too many comments/);
  // The live region is empty and hidden: no result line is baked into the page.
  assert.ok(!/class="notice is-/.test(commentsOf(want)));
  assert.match(commentsOf(want), /<div class="comment-live" id="comment_live" role="status" aria-live="polite"><\/div>/);
});

test("a post lists the newest 100 approved comments, oldest first, with a link to older ones", async () => {
  // slow-mornings: closed to new comments, but approved ones still show.
  sql(
    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 101) " +
      "INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) " +
      "SELECT (SELECT id FROM posts WHERE slug = 'slow-mornings'), 'Bulk ' || i, 'bulk ' || i, " +
      "'<p>bulk ' || i || '</p>', 'approved', 1700000000000 + i FROM n; " +
      "UPDATE site SET content_version = content_version + 1",
  );
  const section = commentsOf(await (await get("/slow-mornings")).text());
  const shown = [...section.matchAll(/<p>bulk (\d+)<\/p>/g)].map((m) => Number(m[1]));
  console.log("bulk comments shown:", shown.length, "first", shown[0], "last", shown.at(-1));
  assert.equal(shown.length, 100);
  assert.deepEqual(shown, Array.from({ length: 100 }, (_, i) => i + 2), "newest 100, oldest first");
  assert.match(section, /<span class="count">100<\/span>/);
  assert.match(section, /<a rel="next" href="\/slow-mornings\/comments\/2">Older comments<\/a>/);
  const older = commentsOf(await (await get("/slow-mornings/comments/2")).text());
  assert.deepEqual([...older.matchAll(/<p>bulk (\d+)<\/p>/g)].map((m) => Number(m[1])), [1], "the oldest is on page 2");
  assert.ok(!commentsOf(await (await get(POST)).text()).includes("Older comments"), "no link when all fit");
});

test("limits are refused before anything is written", async () => {
  const opts = { client: "limits" };
  await refusedWith("comments.body_invalid", { name: "A", body: "x".repeat(5001) }, opts);
  await refusedWith("comments.body_invalid", { name: "A", body: "   " }, opts);
  await refusedWith("comments.name_invalid", { name: "n".repeat(61), body: "hi" }, opts);
  await refusedWith("comments.name_invalid", { name: "", body: "hi" }, opts);
  await refusedWith("comments.name_invalid", { name: "\u200b\u202e", body: "hi" }, opts);
  await refusedWith("comments.too_many_links", { name: "A", body: "https://a.example/ ".repeat(31) }, opts);
  await refusedWith("comments.form_invalid", {}, { ...opts, raw: `name=A&body=${"x".repeat(64 * 1024)}` });
  await refusedWith("comments.form_invalid", {}, { ...opts, type: "application/json", raw: '{"name":"A","body":"hi"}' });
  await refusedWith("comments.form_invalid", {}, { ...opts, type: "multipart/form-data; boundary=x", raw: "--x--" });
});

test("hostile Markdown is stored raw and rendered safe", async () => {
  // Inline, so the paragraph survives; a line that starts with <script> is an HTML block and
  // is dropped whole, like in posts.
  const body =
    "Hi <script>alert(1)</script> [a](javascript:alert(1)) [b](jav&#x09;ascript:alert(2)) " +
    "[c](JaVaScRiPt:alert(3)) ![x](https://i.example/x.png\" onerror=\"alert(4)) <img src=x onerror=alert(5)> " +
    "[ok](https://ok.example/)";
  const r = await send({ name: "<b>Mallory</b>", body }, { client: "hostile" });
  assert.deepEqual(r, { status: 303, to: pending });
  const [row] = sql("SELECT id, author_name, body FROM comments ORDER BY id DESC LIMIT 1");
  assert.equal(row.body, body, "stored text is the raw Markdown");
  const mod = await fetch(`${worker.url}/__moderate?id=${row.id}&action=approved&role=owner&user=1`, { method: "POST" });
  assert.equal(mod.status, 200);
  const section = commentsOf(await (await get(POST)).text());
  const item = section.split(`id="c${row.id}">`)[1].split("</li>")[0];
  console.log("rendered hostile comment:", item);
  // `onerror=` may survive as visible, escaped text; never as an attribute inside a tag.
  assert.ok(!/<script|<img|<[^>]*\son[a-z]+=|javascript:/i.test(item), item);
  assert.match(item, /<b dir="auto">&lt;b&gt;Mallory&lt;\/b&gt;<\/b>/);
  assert.match(item, /<a href="https:\/\/ok\.example\/" rel="nofollow ugc noopener">ok<\/a>/);
  // Every link in the comment's text is nofollow; the Reply link under it is the theme's own.
  const text = item.split('<div class="comment-body"')[1].split("</div>")[0];
  assert.equal((text.match(/<a /g) ?? []).length, (text.match(/rel="nofollow ugc noopener"/g) ?? []).length);
});

test("the form carries the Turnstile key when key and origin are settings, secret or not", async () => {
  assert.match(commentsOf(await (await get(POST)).text()), /data-turnstile="1x00000000000000000000AA"/);
  // Key and origin set, no secret: the page still shows the widget (it depends on settings
  // only, so a cached page never disagrees with the gate); sending says unavailable.
  const html = await (await fetch(`${noSecret.url}${POST}`)).text();
  assert.match(commentsOf(html), /data-turnstile="1x00000000000000000000AA"/);
});

test("key set, no secret: unavailable, nothing written, no limit count", async () => {
  const limiter = () => sql("SELECT count(*) AS n FROM login_failures", noSecret)[0].n;
  const n = limiter();
  for (let i = 0; i < LIMIT + 2; i++) {
    await refusedWith("comments.unavailable", { name: "A", body: "hi" }, { client: "nosecret-count", w: noSecret });
  }
  assert.equal(limiter(), n, "no limiter row");
});

test("key set, no origin: no form at all, a direct post is unavailable, and setting the origin changes the page", async () => {
  const keep = sql("SELECT value_json FROM settings WHERE key = 'origin'")[0].value_json;
  sql("DELETE FROM settings WHERE key = 'origin'; UPDATE site SET content_version = content_version + 1");
  try {
    assert.doesNotMatch(commentsOf(await (await get(POST)).text()), /data-turnstile|<form/, "no form that could only fail");
    verifyCalls.length = 0;
    const limiterBefore = sql("SELECT count(*) AS n FROM login_failures")[0].n;
    await refusedWith("comments.unavailable", { name: "A", body: "hi" }, { client: "noorigin" });
    assert.equal(verifyCalls.length, 0);
    assert.equal(sql("SELECT count(*) AS n FROM login_failures WHERE key_hash IN (SELECT key_hash FROM login_failures)")[0].n, limiterBefore, "no limiter row");
  } finally {
    sql(`INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '${keep}', 0); UPDATE site SET content_version = content_version + 1`);
  }
  assert.match(commentsOf(await (await get(POST)).text()), /data-turnstile="1x00/, "cache followed the settings");
});

test("a cached page follows a site key change (put_setting bumps the content version)", async () => {
  await get(POST);
  assert.equal((await get(POST)).headers.get("x-plumblog-cache"), "hit");
  sql("UPDATE settings SET value_json = '\"2x00000000000000000000AB\"' WHERE key = 'turnstile_site_key'; UPDATE site SET content_version = content_version + 1");
  const html = await (await get(POST)).text();
  assert.match(commentsOf(html), /data-turnstile="2x00000000000000000000AB"/);
  sql("UPDATE settings SET value_json = '\"1x00000000000000000000AA\"' WHERE key = 'turnstile_site_key'; UPDATE site SET content_version = content_version + 1");
});

test("a post to a missing slug or a bad form makes no siteverify call", async () => {
  verifyCalls.length = 0;
  assert.equal((await send({ name: "A", body: "hi" }, { client: "ghost", slug: "/no-such-post" })).status, 404);
  await refusedWith("comments.body_invalid", { name: "A", body: " " }, { client: "ghost" });
  assert.equal(verifyCalls.length, 0);
});

test("siteverify gets the token, the secret and the sender's address", async () => {
  verifyCalls.length = 0;
  assert.deepEqual(await send({ name: "V", body: "verify call" }, { client: "call" }), { status: 303, to: pending });
  assert.equal(verifyCalls.length, 1);
  assert.equal(verifyCalls[0].get("secret"), "stub-secret-value");
  assert.equal(verifyCalls[0].get("response"), TOKEN);
  assert.equal(verifyCalls[0].get("remoteip"), addressOf("call"));
});

test("a failed spam check writes nothing", async () => {
  const refuse = (client, token, extra = {}) =>
    refusedWith("comments.check_failed", { name: "A", body: "hi", "cf-turnstile-response": token, ...extra }, { client });
  await refuse("no", "no"); // the fake says no
  await refuse("elsewhere", "elsewhere"); // solved on another site
  await refusedWith("comments.check_failed", {}, { client: "missing", raw: "name=A&body=hi" }); // no token
  await refuse("empty", "");
  // Siteverify itself failing is refused too, never let through.
  await refuse("http500", "http500");
  await refuse("garbage", "garbage");
  await refuse("reset", "reset");
});

test("a token is not asked about when there is none", async () => {
  verifyCalls.length = 0;
  await refusedWith("comments.check_failed", {}, { client: "none", raw: "name=A&body=hi" });
  assert.equal(verifyCalls.length, 0, "no siteverify call for an empty token");
});

/**
 * D1 calls of one comment post, from its own `comments.subrequests` line (test builds). The post
 * carries its own request id (`cf-ray`), so a late line from an earlier post is never counted.
 */
async function d1CallsOf(post) {
  const ray = `calls-${randomBytes(8).toString("hex")}`;
  const mine = () => [...worker.log().matchAll(new RegExp(`\\[req=${ray}\\] comments\\.subrequests counted=(\\d+)`, "g"))].map((m) => Number(m[1]));
  await post(ray);
  // The line is written before the answer, but reaches us through wrangler's stdout.
  for (let i = 0; i < 100 && !mine().length; i++) await new Promise((ok) => setTimeout(ok, 50));
  const lines = mine();
  assert.equal(lines.length, 1, `one comments.subrequests line for request ${ray}`);
  return lines[0];
}

test("a malformed token costs no D1 call and no siteverify call (#236)", async () => {
  const bad = { "3000 characters": "a".repeat(3000), "2049 characters": "a".repeat(2049), "a space": "pass pass", "a newline": "pass\npass", "non-ASCII": "p\u00e4sst", "a control character": "pa\u0001ss" };
  for (const [what, token] of Object.entries(bad)) {
    verifyCalls.length = 0;
    const calls = await d1CallsOf((ray) => refusedWith("comments.check_failed", { name: "A", body: "hi", "cf-turnstile-response": token }, { client: `shape-${what}`, ray }));
    console.log(`malformed token (${what}): D1 calls ${calls}, siteverify calls ${verifyCalls.length}`);
    assert.equal(verifyCalls.length, 0, `${what}: no siteverify call`);
    assert.equal(calls, 0, `${what}: no D1 call`);
  }
  // A well-shaped token at the documented limit is still asked about.
  verifyCalls.length = 0;
  await refusedWith("comments.check_failed", { name: "A", body: "hi", "cf-turnstile-response": "a".repeat(2048) }, { client: "shape-2048" });
  assert.equal(verifyCalls.length, 1, "2048 characters reach siteverify");
});

test("5 valid attempts pass, the 6th is rate_limited, with no extra rows and no siteverify call", async () => {
  const before = count();
  for (let i = 0; i < LIMIT; i++) {
    assert.deepEqual(await send({ name: "R", body: `rate ${i}` }, { client: "rate" }), { status: 303, to: pending });
  }
  verifyCalls.length = 0;
  await refusedWith("comments.rate_limited", { name: "R", body: "one too many" }, { client: "rate" });
  await refusedWith("comments.rate_limited", { name: "R", body: "again" }, { client: "rate" });
  assert.equal(verifyCalls.length, 0, "refused before siteverify");
  assert.equal(count(), before + LIMIT);
  // Another address is not affected.
  assert.deepEqual(await send({ name: "R", body: "someone else" }, { client: "rate-other" }), { status: 303, to: pending });
  assert.equal(count(), before + LIMIT + 1);
});

test("failed checks do not count: bad tokens from one address never lock it", async () => {
  const rows = () => sql("SELECT count(*) AS n FROM login_failures")[0].n;
  const n = rows();
  for (let i = 0; i < LIMIT + 2; i++) {
    await refusedWith("comments.check_failed", { name: "F", body: "x", "cf-turnstile-response": "no" }, { client: "once-bad" });
  }
  assert.equal(rows(), n, "no limiter row");
  assert.deepEqual(await send({ name: "F", body: "now valid" }, { client: "once-bad" }), { status: 303, to: pending });
});

test("a flood of bad tokens from many addresses writes nothing at all", async () => {
  const rows = () => sql("SELECT count(*) AS n FROM login_failures")[0].n;
  const limiterBefore = rows();
  const before = snapshot();
  for (let i = 0; i < 10; i++) {
    const r = await send({ name: "Bot", body: "spam", "cf-turnstile-response": "no" }, { client: `bot-${i}` });
    assert.ok(r.to.endsWith("code=comments.check_failed#comments"), r.to);
  }
  assert.equal(rows(), limiterBefore, "0 limiter rows");
  assert.deepEqual(snapshot(), before, "0 comments, 0 system_log rows, same content version");
});

test("a flood of fake tokens from one address: at most 20 siteverify calls, then refused before the call, nothing written", async () => {
  const CHECKS = 20; // CHECKS_PER_WINDOW in crates/worker/src/comments.rs
  const rows = () => sql("SELECT count(*) AS n FROM login_failures")[0].n;
  const limiterBefore = rows();
  const before = snapshot();
  verifyCalls.length = 0;
  const codes = [];
  for (let i = 0; i < CHECKS + 10; i++) {
    const r = await send({ name: "Bot", body: "spam", "cf-turnstile-response": `fake-${i}` }, { client: "flood-one" });
    codes.push(/code=([a-z_.]+)#/.exec(r.to)?.[1]);
  }
  console.log("siteverify calls:", verifyCalls.length, "answers:", JSON.stringify(codes));
  assert.equal(verifyCalls.length, CHECKS, "one outbound call per check up to the cap, none after");
  assert.deepEqual(codes.slice(0, CHECKS), Array(CHECKS).fill("comments.check_failed"));
  assert.deepEqual(codes.slice(CHECKS), Array(10).fill("comments.rate_limited"));
  assert.equal(rows(), limiterBefore, "no limiter row: the counter is in memory");
  assert.deepEqual(snapshot(), before, "0 comments, 0 system_log rows, same content version");
  // Another address is not affected.
  assert.deepEqual(await send({ name: "R", body: "a person" }, { client: "flood-other" }), { status: 303, to: pending });
});

test("an address at the cap is refused without a siteverify call, even with a bad token", async () => {
  for (let i = 0; i < LIMIT; i++) await send({ name: "C", body: `cap ${i}` }, { client: "capped" });
  verifyCalls.length = 0;
  await refusedWith("comments.rate_limited", { name: "C", body: "more", "cf-turnstile-response": "no" }, { client: "capped" });
  await refusedWith("comments.rate_limited", { name: "C", body: "more" }, { client: "capped" });
  assert.equal(verifyCalls.length, 0);
});

test("not configured: no site key, or no secret, refuses with comments.unavailable", async () => {
  // No secret in this Worker's environment.
  await refusedWith("comments.unavailable", { name: "A", body: "hi" }, { client: "nosecret", w: noSecret });
  // No site key in the settings.
  const keep = sql("SELECT value_json FROM settings WHERE key = 'turnstile_site_key'")[0].value_json;
  sql("DELETE FROM settings WHERE key = 'turnstile_site_key'");
  try {
    await refusedWith("comments.unavailable", { name: "A", body: "hi" }, { client: "nokey" });
  } finally {
    sql(`INSERT INTO settings (key, value_json, updated_at) VALUES ('turnstile_site_key', '${keep}', 0)`);
  }
  assert.deepEqual(await send({ name: "A", body: "back on" }, { client: "nokey-after" }), { status: 303, to: pending });
});

test("closed comments are refused: post off, draft, site off", async () => {
  const opts = (slug) => ({ client: "closed", slug });
  const closed = async (slug) => {
    const before = snapshot();
    const r = await send({ name: "A", body: "hi" }, opts(slug));
    console.log(`closed ${slug}:`, r.status, r.to);
    assert.deepEqual(r, { status: 303, to: `${slug}?comment=error&code=comments.closed#comments` });
    assert.deepEqual(snapshot(), before, `${slug}: nothing written`);
  };
  await closed("/slow-mornings");
  assert.match(commentsOf(await (await get("/slow-mornings")).text()), /Comments are closed\./);
  // A draft has no public page, so its form is a 404 like a missing post (it was "closed"
  // while the reader site served only the sample).
  const draft = snapshot();
  assert.equal((await send({ name: "A", body: "hi" }, opts("/why-small-tools"))).status, 404);
  assert.deepEqual(snapshot(), draft);
  const before = snapshot();
  assert.equal((await send({ name: "A", body: "hi" }, opts("/no-such-post"))).status, 404);
  assert.deepEqual(snapshot(), before);

  // Site switch off: the form is gone and posts are refused, but an approved comment stays.
  sql("INSERT INTO comments (post_id, author_name, body, status, created_at) SELECT id, 'Kept', 'Approved before the switch.', 'approved', 1 FROM posts WHERE slug = 'first-post'");
  sql("INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'false', 0)");
  bump();
  try {
    await closed(POST);
    const page = await (await get(POST)).text();
    assert.ok(!page.includes(`action="${POST}/comments"`), "site off: no form");
    assert.ok(commentsOf(page).includes("Approved before the switch."), "site off: approved comments stay");
  } finally {
    sql("DELETE FROM settings WHERE key = 'site_comments'");
    sql("DELETE FROM comments WHERE author_name = 'Kept'");
    bump();
  }
  // Unset is on: the form is back and a post is accepted.
  assert.ok((await (await get(POST)).text()).includes(`action="${POST}/comments"`), "unset: form is back");
  assert.deepEqual(await send({ name: "A", body: "on again" }, { client: "switch-on" }), { status: 303, to: pending });
});

test("a full-length Vietnamese comment fits the form cap", async () => {
  // Worst case: every character is 3 bytes of UTF-8, 9 bytes percent-encoded (about 45 KB).
  const body = "\u1edd".repeat(4999) + "x";
  assert.equal([...body].length, 5000);
  const encoded = new URLSearchParams({ "cf-turnstile-response": TOKEN, name: "Vi\u1ec7t", body }).toString();
  console.log("Vietnamese form bytes:", encoded.length);
  assert.ok(encoded.length > 40 * 1024 && encoded.length <= 64 * 1024, `${encoded.length}`);
  assert.deepEqual(await send({}, { client: "vietnamese", raw: encoded }), { status: 303, to: pending });
  const [row] = sql("SELECT body FROM comments ORDER BY id DESC LIMIT 1");
  assert.equal(row.body, body);
});

test("CRLF line breaks count once and are stored as LF", async () => {
  // 4,998 characters plus two CRLF breaks: 5,002 raw, 5,000 once normalised.
  const body = `${"a".repeat(2499)}\r\n${"b".repeat(2498)}\rc`;
  assert.equal(body.length, 5001);
  const crlf = `${"a".repeat(2499)}\r\n${"b".repeat(2498)}\r\nc`;
  assert.equal(crlf.length, 5002);
  for (const text of [body, crlf]) {
    assert.deepEqual(await send({ name: "Line", body: text }, { client: "crlf" }), { status: 303, to: pending });
    const [row] = sql("SELECT body, length(body) AS n FROM comments ORDER BY id DESC LIMIT 1");
    assert.ok(!row.body.includes("\r"), "no CR stored");
    assert.equal(row.n, 5000);
  }
});

test("a row from before body_html is rendered from its Markdown", async () => {
  sql(
    "INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) " +
      "SELECT id, 'Old', '*null html*', NULL, 'approved', 1 FROM posts WHERE slug = 'notes-from-da-lat'; " +
      "UPDATE site SET content_version = content_version + 1",
  );
  const section = commentsOf(await (await get("/notes-from-da-lat")).text());
  assert.match(section, /<div class="comment-body" dir="auto">(?:<!--pb-u-->)?<p><em>null html<\/em><\/p>/);
});
