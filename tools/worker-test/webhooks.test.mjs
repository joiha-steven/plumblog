// Outgoing webhooks on the real Worker and local D1, to a local receiver that checks the
// Standard Webhooks signature with node:crypto (independent of the Rust code that signs).
// Webhooks are created and events emitted through the test-only /__webhooks/* routes
// (crates/worker/src/webhooks/test_routes.rs); retries and publishing go through cron.
import assert from "node:assert/strict";
import { createHash, createHmac, randomBytes, timingSafeEqual } from "node:crypto";
import { createServer } from "node:http";
import { after, afterEach, before, beforeEach, test } from "node:test";
import { d1Sql, startWorker } from "./harness.mjs";
import { cron } from "./subreq.mjs";

const MIN_MS = 60_000;
let worker;
let recv;

/** Records every request; answers by path. `/hang` never answers. */
function startReceiver() {
  const hits = [];
  const server = createServer((req, res) => {
    let body = "";
    req.on("data", (d) => (body += d));
    req.on("end", () => {
      hits.push({ path: req.url, headers: req.headers, body, at: Date.now() });
      if (req.url === "/fail") return res.writeHead(500).end("no");
      if (req.url === "/redirect") {
        return res.writeHead(302, { location: `http://127.0.0.1:${server.address().port}/redirected` }).end();
      }
      if (req.url === "/hang") return; // never answers
      res.writeHead(200).end("ok");
    });
  });
  return new Promise((ok) =>
    server.listen(0, "127.0.0.1", () =>
      ok({
        hits,
        url: (path) => `http://127.0.0.1:${server.address().port}${path}`,
        close: () => new Promise((done) => { server.closeAllConnections(); server.close(done); }),
      }),
    ),
  );
}

/** Standard Webhooks verification, as a receiver would write it. */
function verify(hit, secret) {
  const id = hit.headers["webhook-id"];
  const ts = hit.headers["webhook-timestamp"];
  const key = Buffer.from(secret.replace(/^whsec_/, ""), "base64");
  const want = createHmac("sha256", key).update(`${id}.${ts}.${hit.body}`).digest();
  const fresh = Math.abs(Date.now() / 1000 - Number(ts)) <= 300;
  const ok = (hit.headers["webhook-signature"] ?? "").split(" ").some((part) => {
    const [v, sig] = part.split(",");
    const got = Buffer.from(sig ?? "", "base64");
    return v === "v1" && got.length === want.length && timingSafeEqual(got, want);
  });
  return ok && fresh;
}

function sql(command) {
  return d1Sql(worker.state, command);
}

async function post(path, params = {}) {
  const res = await fetch(`${worker.url}${path}?${new URLSearchParams(params)}`, { method: "POST" });
  return { status: res.status, body: await res.text() };
}

async function until(what, fn, ms = 15_000) {
  const end = Date.now() + ms;
  // The reads are synchronous SQLite calls that can wait on the Worker's write lock (up to 10 s each), and the
  // deadline is only looked at between them: a run that timed out says how long its slowest read took, so a
  // stalled reader (not a Worker that never delivered) shows in the failure itself (CI run 48396590936).
  // The Worker's own log comes with it: a save that failed there says so in one line and nowhere else.
  let slowest = 0;
  const from = worker.log().length;
  for (let polls = 1; ; polls++) {
    const t = Date.now();
    const v = await fn();
    slowest = Math.max(slowest, Date.now() - t);
    if (v) return v;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}: ${polls} reads in ${ms} ms plus overrun, slowest read ${slowest} ms; ${recv.hits.length} requests received; Worker log since:\n${worker.log().slice(from).slice(-3000)}`);
    await new Promise((r) => setTimeout(r, 100));
  }
}

const deliveries = () =>
  sql("SELECT id, webhook_id, msg_id, event, attempts, next_at_ms, last_status, last_error FROM webhook_deliveries ORDER BY id");
const deliveryLog = () => sql("SELECT kind, error_code, detail FROM system_log WHERE kind = 'webhook.delivery' ORDER BY id");
// The Worker saves the delivery row first and logs the outcome after it, so a read of the log
// right after the row appears can come first. Wait for the entries the test expects (the
// assertions after it still check the exact count).
const deliveryLogAfter = (n) => until(`${n} delivery log entries`, () => {
  const rows = deliveryLog();
  return rows.length >= n && rows;
});
const finished = (row) => row && row.next_at_ms === null;

async function create(path, events = "post.published", params = {}) {
  const r = await post("/__webhooks/create", { url: recv.url(path), events, ...params });
  assert.equal(r.status, 200, r.body);
  return JSON.parse(r.body);
}

let postId;
// An owner token for the write routes (the API, which MCP and the admin go through too).
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
before(async () => {
  worker = await startWorker();
  recv = await startReceiver();
  const seeded = await post("/__seed");
  assert.equal(seeded.status, 200, seeded.body);
  postId = sql("SELECT id FROM posts WHERE status = 'published' ORDER BY id LIMIT 1")[0].id;
  const sha = createHash("sha256").update(OWNER).digest("hex");
  sql(
    "INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) " +
      `SELECT id, 'webhooks-test', '${sha}', 'owner', 0, NULL, NULL FROM users WHERE role = 'owner' ORDER BY id LIMIT 1`,
  );
});

async function api(method, path, body) {
  const res = await fetch(`${worker.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${OWNER}`, origin: worker.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  assert.ok(res.status < 300, `${method} ${path}: ${res.status} ${raw}`);
  return raw ? JSON.parse(raw) : null;
}

/** The `d1.batch` lines the Worker logged while `fn` ran: `{ what, parts }`. */
async function batchesOf(fn) {
  const start = worker.log().length;
  await fn();
  const find = () => [...worker.log().slice(start).matchAll(/d1\.batch (\S+) statements=\d+ rows_written=\d+ parts=(\S+)/g)];
  // wrangler forwards the Worker's log a moment after the answer.
  for (let i = 0; i < 50 && find().length === 0; i++) await new Promise((r) => setTimeout(r, 100));
  await new Promise((r) => setTimeout(r, 300));
  return find().map((m) => ({ what: m[1], parts: m[2] }));
}

/** Queued rows of `event`, payloads parsed. */
const queuedOf = (event) =>
  sql(`SELECT webhook_id, event, payload FROM webhook_deliveries WHERE event = '${event}' ORDER BY id`).map((r) => ({ ...r, payload: JSON.parse(r.payload) }));
after(async () => {
  await recv?.close();
  await worker?.stop();
});
beforeEach(() => {
  sql("DELETE FROM webhook_deliveries; DELETE FROM webhooks; DELETE FROM system_log;");
  recv.hits.length = 0;
});

// A delivery's log entry is written after its row and after the receiver saw the request, so a
// test can end first and the entry then lands in the next test's log (#511). Each test waits
// for one entry per attempt it made.
afterEach(() => until("this test's delivery log entries", () => {
  const attempts = sql("SELECT coalesce(sum(attempts), 0) AS n FROM webhook_deliveries")[0].n;
  return deliveryLog().length >= Math.max(attempts, recv.hits.length);
}));

test("success: one signed request, row delivered, one log entry with the host only", async () => {
  const hook = await create("/ok");
  assert.match(hook.secret, /^whsec_[A-Za-z0-9+/]{43}=$/);
  const r = await post("/__webhooks/emit", { event: "post.published", post: postId });
  assert.equal(r.status, 200, r.body);
  const row = await until("delivered row", () => finished(deliveries()[0]) && deliveries()[0]);
  await new Promise((res) => setTimeout(res, 500)); // nothing more may arrive
  assert.equal(recv.hits.length, 1, "exactly one request");
  const hit = recv.hits[0];
  const body = JSON.parse(hit.body);
  console.log("received headers:", JSON.stringify({ ...hit.headers, "webhook-signature": "(checked)" }));
  console.log("received body:", hit.body);
  console.log("signature valid (node:crypto):", verify(hit, hook.secret));
  console.log("delivery row:", JSON.stringify(row));
  assert.ok(verify(hit, hook.secret), "Standard Webhooks signature");
  assert.equal(hit.headers["content-type"], "application/json");
  assert.equal(hit.headers["webhook-id"], row.msg_id);
  assert.match(row.msg_id, /^msg_[0-9a-f]{32}$/);
  assert.deepEqual(Object.keys(body).sort(), ["created_at", "data", "id", "type"]);
  assert.equal(body.id, row.msg_id);
  assert.equal(body.type, "post.published");
  assert.equal(body.data.post_id, postId);
  assert.match(body.data.url, /^https:\/\/blog\.test\/[a-z0-9-]+$/);
  assert.equal(body.data.previous_url, undefined);
  assert.deepEqual([row.attempts, row.last_status, row.last_error], [1, 200, null]);

  const log = await deliveryLogAfter(1);
  console.log("system_log webhook.delivery:", JSON.stringify(log));
  assert.equal(log.length, 1);
  assert.equal(log[0].error_code, null);
  assert.match(log[0].detail, /\nhost\t/);
  assert.ok(!log[0].detail.includes("/ok") && !log[0].detail.includes("http"), "no URL or path");
  const b64 = hook.secret.slice("whsec_".length);
  assert.ok(!log[0].detail.includes(b64), "no secret");

  const stored = sql("SELECT secret FROM webhooks")[0].secret;
  console.log("webhooks.secret in D1:", stored);
  assert.match(stored, /^v1:/);
  assert.ok(!stored.includes(b64), "stored sealed, not in clear");
});

test("failure then retry: 500 schedules +10 min; cron resends the same id and body", async () => {
  const hook = await create("/fail");
  await post("/__webhooks/emit", { event: "post.published", post: postId });
  const first = await until("attempt 1", () => {
    const d = deliveries()[0];
    return d && d.attempts === 1 && d.last_status === 500 && d;
  });
  const delay = first.next_at_ms - Date.now();
  console.log("after attempt 1:", JSON.stringify(first), `next in ${Math.round(delay / 1000)} s`);
  assert.equal(first.last_error, "status");
  assert.ok(delay > 9 * MIN_MS && delay <= 10 * MIN_MS, `next_at about +10 min, got ${delay} ms`);
  const log1 = await deliveryLogAfter(1);
  console.log("system_log after attempt 1:", JSON.stringify(log1));
  assert.equal(log1.length, 1);
  assert.equal(log1[0].error_code, "webhook.delivery_failed");
  assert.match(log1[0].detail, /\nreason\tstatus/);

  sql(`UPDATE webhook_deliveries SET next_at_ms = ${Date.now()} WHERE id = ${first.id}`);
  await cron(worker);
  await until("attempt 2", () => recv.hits.length >= 2);
  const second = deliveries()[0];
  console.log("after attempt 2:", JSON.stringify(second));
  const [a, b] = recv.hits;
  assert.equal(b.headers["webhook-id"], a.headers["webhook-id"], "same webhook-id for dedup");
  assert.equal(b.body, a.body, "same bytes");
  assert.ok(verify(b, hook.secret));
  assert.equal(second.attempts, 2);
  const delay2 = second.next_at_ms - Date.now();
  assert.ok(delay2 > 55 * MIN_MS && delay2 <= 60 * MIN_MS, `then +1 h, got ${delay2} ms`);
});

test("rotation (#210): a delivery queued before it and one after both verify with the new secret only", async () => {
  // An owner-scope token for the API route (the seed's owner).
  const token = `plb_${randomBytes(32).toString("base64url")}`;
  const [{ id: owner }] = sql("SELECT id FROM users WHERE role = 'owner' ORDER BY id LIMIT 1");
  const hash = createHash("sha256").update(token).digest("hex");
  sql(`INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (${owner}, 'rotate', '${hash}', 'owner', ${Date.now()}, NULL, NULL)`);
  const hook = await create("/ok");
  // Queued, not yet sent (attempts 0), as a write route leaves it before its first send.
  sql(
    `INSERT INTO webhook_deliveries (webhook_id, msg_id, event, payload, attempts, next_at_ms, last_status, last_error, created_at_ms) ` +
      `VALUES (${hook.id}, 'msg_queued0000000000000000000000000', 'post.published', '{"type":"post.published"}', 0, ${Date.now()}, NULL, NULL, ${Date.now()})`,
  );
  const res = await fetch(`${worker.url}/api/v1/webhooks/${hook.id}/secret`, { method: "POST", headers: { authorization: `Bearer ${token}` } });
  const rotated = await res.json();
  assert.equal(res.status, 200, JSON.stringify(rotated));
  assert.notEqual(rotated.secret, hook.secret);
  assert.equal(recv.hits.length, 0, "rotating sends nothing");

  await cron(worker);
  const queued = await until("the queued delivery", () => recv.hits.find((h) => h.headers["webhook-id"] === "msg_queued0000000000000000000000000"));
  console.log("queued before rotation: new secret", verify(queued, rotated.secret), "old secret", verify(queued, hook.secret));
  assert.ok(verify(queued, rotated.secret), "signed with the new secret");
  assert.ok(!verify(queued, hook.secret), "the old secret no longer verifies");

  await post("/__webhooks/emit", { event: "post.published", post: postId });
  const fresh = await until("a delivery after rotation", () => recv.hits.find((h) => h.headers["webhook-id"] !== "msg_queued0000000000000000000000000"));
  assert.ok(verify(fresh, rotated.secret) && !verify(fresh, hook.secret));
});

test("redirect: a 302 is not followed and counts as a failure", async () => {
  await create("/redirect");
  await post("/__webhooks/emit", { event: "post.published", post: postId });
  const row = await until("attempt 1", () => {
    const d = deliveries()[0];
    return d && d.attempts === 1 && d.last_error && d;
  });
  await new Promise((r) => setTimeout(r, 300));
  console.log("redirect row:", JSON.stringify(row), "paths hit:", recv.hits.map((h) => h.path));
  assert.deepEqual([row.last_status, row.last_error], [302, "redirect"]);
  assert.deepEqual(recv.hits.map((h) => h.path), ["/redirect"], "/redirected never hit");
});

test("timeout: a receiver that never answers ends as timeout after about 10 s", async () => {
  await create("/hang");
  const start = Date.now();
  await post("/__webhooks/emit", { event: "post.published", post: postId });
  const row = await until("timeout", () => {
    const d = deliveries()[0];
    return d && d.last_error && d;
  }, 25_000);
  const took = Date.now() - start;
  console.log("timeout row:", JSON.stringify(row), `after ${took} ms`);
  assert.equal(row.last_error, "timeout");
  assert.equal(row.last_status, null);
  // The timeout is 10 s. No upper bound: wall time under load is not the product's timeout,
  // and `until` above already fails the test if the row is not there after 25 s.
  assert.ok(took >= 9_500, `took ${took} ms`);
});

test("SSRF: refused URLs save nothing; a tampered row is checked again before sending", async () => {
  const refused = [
    "https://localhost./",
    "https://127.0.0.1/",
    "http://example.com/",
    "https://[::ffff:127.0.0.1]/",
    recv.url("/ok"), // the test receiver itself, under the production policy
  ];
  for (const url of refused) {
    const r = await post("/__webhooks/create", { url, events: "post.published", policy: "production" });
    console.log(`create ${url} (production policy) ->`, r.status, r.body);
    assert.equal(r.status, 400);
    assert.equal(JSON.parse(r.body).error, "webhook.url_blocked");
  }
  assert.equal(sql("SELECT count(*) AS n FROM webhooks")[0].n, 0, "nothing saved");

  // A row changed in D1 after creation: the production policy refuses it before any fetch.
  const hook = await create("/ok");
  sql(`UPDATE webhooks SET url = '${recv.url("/tampered")}' WHERE id = ${hook.id}`);
  const now = Date.now();
  sql(
    "INSERT INTO webhook_deliveries (webhook_id, msg_id, event, payload, next_at_ms, created_at_ms) " +
      `VALUES (${hook.id}, 'msg_tampered', 'post.published', '{}', ${now}, ${now})`,
  );
  const run = await post("/__webhooks/deliver", { policy: "production" });
  const row = deliveries()[0];
  console.log("production run:", run.body, "row:", JSON.stringify(row));
  assert.equal(row.last_error, "url_blocked");
  assert.equal(recv.hits.length, 0, "receiver never contacted");

  // The cron path (test policy here, which still refuses everything but http://127.0.0.1).
  sql(`UPDATE webhooks SET url = 'https://169.254.169.254/latest/meta-data' WHERE id = ${hook.id}`);
  sql(`UPDATE webhook_deliveries SET next_at_ms = ${Date.now()}, last_error = NULL WHERE id = ${row.id}`);
  await cron(worker);
  const cronRow = await until("cron attempt", () => {
    const d = deliveries()[0];
    return d.last_error && d;
  });
  const log = await deliveryLogAfter(2);
  console.log("cron row:", JSON.stringify(cronRow), "log:", JSON.stringify(log));
  assert.equal(cronRow.last_error, "url_blocked");
  assert.equal(log.length, 2, "one entry per refused attempt (production run, then cron)");
  assert.ok(log.every((l) => l.error_code === "webhook.url_blocked" && /\nurl_rule\t/.test(l.detail)));
  assert.ok(!log.some((l) => l.detail.includes("169.254") || l.detail.includes("tampered")));
});

test("cron publish_due: a scheduled post that is due sends post.published", async () => {
  const hook = await create("/ok");
  const now = Date.now();
  sql(
    "INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) " +
      `SELECT 'post', 0, 'en', 'due-now', 'scheduled', ${now - 1000}, id, 'Due now', 'x', '<p>x</p>', ${now}, ${now} FROM users ORDER BY id LIMIT 1; ` +
      "UPDATE posts SET translation_group = id WHERE slug = 'due-now';",
  );
  await cron(worker);
  const hit = await until("post.published", () => recv.hits.find((h) => JSON.parse(h.body).data.slug === "due-now"));
  const body = JSON.parse(hit.body);
  const status = sql("SELECT status FROM posts WHERE slug = 'due-now'")[0].status;
  const job = sql("SELECT error_code, detail FROM system_log WHERE kind = 'job.run' ORDER BY id");
  console.log("cron delivered:", hit.body);
  console.log("post status:", status, "job.run:", JSON.stringify(job));
  assert.ok(verify(hit, hook.secret));
  assert.equal(body.type, "post.published");
  assert.equal(body.data.url, "https://blog.test/due-now");
  assert.equal(status, "published");
  assert.ok(job.some((j) => j.detail.startsWith("posts.publish_due\npublished\t1")));
});

test("cron publish_due queues post.published in the publish batch itself, never in a second write", async () => {
  await create("/ok");
  await create("/ok");
  const now = Date.now();
  sql(
    "INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) " +
      `SELECT 'post', 0, 'en', 'due-atomic', 'scheduled', ${now - 1000}, id, 'Due atomic', 'x', '<p>x</p>', ${now}, ${now} FROM users ORDER BY id LIMIT 1; ` +
      "UPDATE posts SET translation_group = id WHERE slug = 'due-atomic';",
  );
  const id = sql("SELECT id FROM posts WHERE slug = 'due-atomic'")[0].id;
  const batches = await batchesOf(() => cron(worker));
  const publish = batches.filter((b) => b.what === "publish_due");
  console.log("cron batches:", JSON.stringify(batches));
  assert.equal(publish.length, 1, "one publish batch");
  // The post's update, then its rows right after it (counts are rows written, indexes and
  // triggers included): one transaction.
  assert.match(publish[0].parts, /publish_due:[1-9]\d*,queue_deliveries:[1-9]\d*$/, "the post and its rows, in one batch");
  assert.ok(!batches.some((b) => b.what === "add_deliveries"), "no separate enqueue write a kill could split off");
  const rows = queuedOf("post.published").filter((r) => r.payload.data.post_id === id);
  assert.equal(rows.length, 2);
  assert.equal(rows[0].payload.data.url, "https://blog.test/due-atomic");
  sql(`DELETE FROM posts WHERE id = ${id}`);
});

test("cron publish_due logs the rows D1 inserted, and warns when fewer than were built (a webhook deleted meanwhile)", async () => {
  await create("/ok");
  await create("/ok");
  const now = Date.now();
  sql(
    "INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) " +
      `SELECT 'post', 0, 'en', 'due-gap', 'scheduled', ${now - 1000}, id, 'Due gap', 'x', '<p>x</p>', ${now}, ${now} FROM users ORDER BY id LIMIT 1; ` +
      "UPDATE posts SET translation_group = id WHERE slug = 'due-gap';",
  );
  const id = sql("SELECT id FROM posts WHERE slug = 'due-gap'")[0].id;
  // The publish update removes one webhook before the queue statement runs (what a delete
  // between the cron's read and its batch does): that statement inserts for the other only.
  sql(
    "CREATE TRIGGER gap_drop AFTER UPDATE OF status ON posts WHEN NEW.slug = 'due-gap' BEGIN " +
      "DELETE FROM webhooks WHERE id = (SELECT min(id) FROM webhooks); END;",
  );
  try {
    await cron(worker);
    assert.equal(queuedOf("post.published").filter((r) => r.payload.data.post_id === id).length, 1, "one row inserted, for the webhook that was left");
    const log = worker.log();
    assert.match(log, /job\.run \S*publish_due\S* published=1 deliveries=1 skipped=0/, "deliveries= counts the inserted rows");
    assert.match(log, /queue gap: built 2 deliveries, inserted 1/, "the gap is logged as an error");
  } finally {
    sql(`DROP TRIGGER IF EXISTS gap_drop; DELETE FROM posts WHERE id = ${id};`);
  }
});

test("API writes queue their webhook in the write's own batch: create, update, unpublish, trash, restore", async () => {
  await create("/ok", "post.published,post.updated,post.deleted");
  const seen = [];
  const step = async (name, fn) => {
    const before = sql("SELECT count(*) AS n FROM webhook_deliveries")[0].n;
    const batches = await batchesOf(fn);
    const rows = sql(`SELECT event, payload FROM webhook_deliveries ORDER BY id LIMIT -1 OFFSET ${before}`).map((r) => ({ event: r.event, data: JSON.parse(r.payload).data }));
    const carried = batches.filter((b) => /queue_deliveries:[1-9]/.test(b.parts)).map((b) => b.what);
    seen.push({ name, events: rows.map((r) => r.event), batches: carried });
    return rows;
  };
  // A draft: nothing.
  let made;
  let rows = await step("create draft", async () => {
    made = await api("POST", "/posts", { title: "Hook draft", slug: "hook-draft", markdown: "Draft." });
  });
  assert.deepEqual(rows, []);
  const id = made.post?.id ?? made.id;
  const version = () => sql(`SELECT version FROM posts WHERE id = ${id}`)[0].version;
  // Draft -> published: post.published with the real id and URL.
  rows = await step("publish", () => api("PATCH", `/posts/${id}`, { expected_version: version(), status: "published", published_at: Date.now() - 1000 }));
  assert.deepEqual(rows.map((r) => [r.event, r.data.post_id, r.data.url]), [["post.published", id, "https://blog.test/hook-draft"]]);
  // A visible edit: post.updated; a slug change carries previous_url.
  rows = await step("rename", () => api("PATCH", `/posts/${id}`, { expected_version: version(), slug: "hook-live" }));
  assert.deepEqual(rows.map((r) => [r.event, r.data.url, r.data.previous_url]), [["post.updated", "https://blog.test/hook-live", "https://blog.test/hook-draft"]]);
  // A save that changes nothing a receiver sees: nothing.
  rows = await step("no-op save", () => api("PATCH", `/posts/${id}`, { expected_version: version(), pinned: true }));
  assert.deepEqual(rows, []);
  // Trash a live post: post.deleted; restore: post.published again.
  rows = await step("trash", () => api("POST", `/posts/${id}/trash`));
  assert.deepEqual(rows.map((r) => [r.event, r.data.post_id]), [["post.deleted", id]]);
  rows = await step("restore", () => api("POST", `/posts/${id}/restore`));
  assert.deepEqual(rows.map((r) => r.event), ["post.published"]);
  // Unpublish: post.deleted. Delete from the trash after that: nothing more (it left published already).
  rows = await step("unpublish", () => api("PATCH", `/posts/${id}`, { expected_version: version(), status: "draft", published_at: null }));
  assert.deepEqual(rows.map((r) => r.event), ["post.deleted"]);
  await step("trash draft", () => api("POST", `/posts/${id}/trash`));
  rows = await step("delete", () => api("DELETE", `/posts/${id}`));
  assert.deepEqual(rows, []);
  // Created straight as published: the payload gets the new id inside the insert's batch.
  rows = await step("create published", async () => {
    made = await api("POST", "/posts", { title: "Hook new", slug: "hook-new", markdown: "New.", status: "published" });
  });
  const newId = made.post?.id ?? made.id;
  assert.deepEqual(rows.map((r) => [r.event, r.data.post_id, r.data.slug]), [["post.published", newId, "hook-new"]]);
  console.log("events per write:", JSON.stringify(seen));
  for (const s of seen) {
    if (s.events.length) assert.deepEqual(s.batches, [s.name.startsWith("trash") ? "trash_post" : s.name === "restore" ? "restore_post" : "save_post"], `${s.name}: queued in the write's own batch`);
  }
  // The cron run sends them, signed.
  await cron(worker);
  await until("deliveries sent", () => sql("SELECT count(*) AS n FROM webhook_deliveries WHERE next_at_ms IS NOT NULL")[0].n === 0);
  sql(`DELETE FROM posts WHERE id = ${newId}`);
});

test("a replayed update or create (lost answer, sent again) queues no second event", async () => {
  await create("/ok", "post.published,post.updated,post.deleted");
  const count = () => sql("SELECT count(*) AS n FROM webhook_deliveries")[0].n;
  // A create sent twice with its client_id: the second answers with the first's post.
  const body = { title: "Replay me", slug: "replay-me", markdown: "Once.", status: "published", client_id: "replay-create-1" };
  const made = await api("POST", "/posts", body);
  const id = made.post?.id ?? made.id;
  assert.equal(count(), 1, "the create queued its post.published");
  const again = await api("POST", "/posts", body);
  assert.equal(again.post?.id ?? again.id, id, "the replay answers with the same post");
  assert.equal(count(), 1, "a replayed create queues nothing");
  // An update sent twice from the same version: the second finds the post already equal.
  const v = sql(`SELECT version FROM posts WHERE id = ${id}`)[0].version;
  const edit = { expected_version: v, title: "Replay me, edited" };
  await api("PATCH", `/posts/${id}`, edit);
  assert.deepEqual(sql("SELECT event FROM webhook_deliveries ORDER BY id").map((r) => r.event), ["post.published", "post.updated"]);
  await api("PATCH", `/posts/${id}`, edit);
  assert.equal(count(), 2, "a replayed update queues nothing");
  sql(`DELETE FROM posts WHERE id = ${id}`);
});

test("a trash that misses on a conflict queues nothing; its retry (permission checked again) queues one post.deleted", async () => {
  await create("/ok", "post.published,post.updated,post.deleted");
  // A writer, with a token, owning a published post.
  const now = Date.now();
  const writer = `plb_${randomBytes(32).toString("base64url")}`;
  const sha = createHash("sha256").update(writer).digest("hex");
  sql(
    "INSERT INTO users (login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) " +
      `VALUES ('race-writer', 'race-writer', 'Race Writer', 'writer', NULL, NULL, ${now}, ${now}); ` +
      "INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) " +
      `SELECT id, 'race', '${sha}', 'writer', 0, NULL, NULL FROM users WHERE login = 'race-writer'; ` +
      "INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) " +
      `SELECT 'post', 0, 'en', 'race-post', 'published', ${now - 1000}, id, 'Race', 'x', '<p>x</p>', ${now}, ${now} FROM users WHERE login = 'race-writer'; ` +
      "UPDATE posts SET translation_group = id WHERE slug = 'race-post';",
  );
  const id = sql("SELECT id FROM posts WHERE slug = 'race-post'")[0].id;
  const owner = sql("SELECT id FROM users WHERE role = 'owner' ORDER BY id LIMIT 1")[0].id;
  // The race, made certain: the trash batch's first statement (the content-version bump, run
  // because the post is live) gives the post to the owner and moves its version, so the
  // trash itself misses and the handler reads the post again.
  sql(
    "CREATE TRIGGER race_reassign AFTER UPDATE OF content_version ON site " +
      `WHEN (SELECT author_id FROM posts WHERE id = ${id}) <> ${owner} BEGIN ` +
      `UPDATE posts SET author_id = ${owner}, version = version + 1 WHERE id = ${id}; END;`,
  );
  try {
    const res = await fetch(`${worker.url}/api/v1/posts/${id}/trash`, {
      method: "POST",
      headers: { authorization: `Bearer ${writer}`, origin: worker.url },
    });
    const text = await res.text();
    const row = sql(`SELECT status, author_id, version FROM posts WHERE id = ${id}`)[0];
    assert.equal(row.author_id, owner, "the race happened: the post now belongs to the owner");
    assert.equal(row.version, 3, "1, moved by the race to 2, trashed by the retry to 3");
    // Writers hold post.delete_any (Permission::roles), so the re-check lets this one through.
    assert.equal(res.status, 200, text);
    assert.equal(row.status, "trashed");
    // The missed first try ran its queue statement too: changes() = 0 kept it from inserting.
    const queued = sql("SELECT event, payload FROM webhook_deliveries ORDER BY id");
    assert.deepEqual(queued.map((r) => [r.event, JSON.parse(r.payload).data.post_id]), [["post.deleted", id]], "one webhook, one row: the retry's");
  } finally {
    sql(`DROP TRIGGER IF EXISTS race_reassign; DELETE FROM posts WHERE id = ${id}; DELETE FROM api_tokens WHERE name = 'race'; DELETE FROM users WHERE login = 'race-writer';`);
  }
});
