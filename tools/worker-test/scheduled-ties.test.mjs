// Scheduled posts at the edges scheduled-edges.test.mjs leaves out, with a webhook listening:
// a time already past is refused (an old scheduled post still saves); two posts due at the same
// instant publish once each with one `post.published` each, also when a reader request races
// the cron; and a publish batch that fails half-way leaves every post scheduled with nothing
// queued, so the next run publishes each once (docs/ARCHITECTURE.md, scheduled posts).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { NORMAL, createHook, cron, receiver } from "./subreq.mjs";

const T = Date.now();
const HOUR = 3_600_000;
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");
const ORIGIN = "https://blog.test";
let w;
let recv;

before(async () => {
  recv = await receiver();
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', '', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"${ORIGIN}"', ${T});`,
  });
  await createHook(w, recv);
});
after(async () => {
  await w?.stop();
  await recv?.close();
});

const api = async (method, path, body) => {
  const res = await fetch(`${w.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${TOKEN}`, origin: w.url, "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  return { status: res.status, json: raw ? JSON.parse(raw) : null };
};
const text = async (path) => (await fetch(`${w.url}${path}`)).text();
const row = (id) => w.query(`SELECT status, version, published_at AS at FROM posts WHERE id = ${id}`)[0];
/** `post.published` deliveries queued for post `id`, and how many distinct message ids they carry. */
const queued = (id) =>
  w.query(
    `SELECT COUNT(*) AS n, COUNT(DISTINCT msg_id) AS msgs FROM webhook_deliveries
     WHERE event = 'post.published' AND json_extract(payload, '$.data.post_id') = ${id}`,
  )[0];

/** Schedules a post in the future, then moves its time to `at` in D1 (the API refuses a past one). */
async function schedule(slug, at) {
  const res = await api("POST", "/posts", { lang: "en", slug, title: `Tie ${slug}`, markdown: "Body", status: "scheduled", published_at: Date.now() + 3 * HOUR });
  assert.equal(res.status, 201, JSON.stringify(res.json));
  w.exec(`UPDATE posts SET published_at = ${at} WHERE id = ${res.json.id}`);
  return res.json.id;
}

test("a time already past is refused; an old scheduled post whose time passed still saves", async () => {
  const before = w.query("SELECT COUNT(*) AS n FROM posts")[0].n;
  const past = await api("POST", "/posts", { lang: "en", slug: "tie-past", title: "Past", markdown: "x", status: "scheduled", published_at: Date.now() - 60_000 });
  assert.ok(past.status >= 400 && past.status < 500, `${past.status}`);
  assert.match(JSON.stringify(past.json), /published_at/, "the error names the field");
  assert.equal(w.query("SELECT COUNT(*) AS n FROM posts")[0].n, before, "nothing was created");

  // Future first, then its time passes with no cron or reader to publish it yet.
  const made = await api("POST", "/posts", { lang: "en", slug: "tie-old", title: "Old", markdown: "x", status: "scheduled", published_at: Date.now() + 3 * HOUR });
  assert.equal(made.status, 201, JSON.stringify(made.json));
  const id = made.json.id;
  const at = Date.now() - HOUR;
  w.exec(`UPDATE posts SET published_at = ${at} WHERE id = ${id}`);
  const v = row(id).version;
  const moved = await api("PATCH", `/posts/${id}`, { published_at: Date.now() - 60_000, expected_version: v });
  assert.ok(moved.status >= 400 && moved.status < 500, `moving it into the past: ${moved.status}`);
  assert.equal(row(id).at, at, "the refused move changed nothing");
  const edited = await api("PATCH", `/posts/${id}`, { title: "Old, edited", expected_version: v });
  assert.equal(edited.status, 200, JSON.stringify(edited.json));
  assert.deepEqual({ ...row(id) }, { status: "scheduled", version: v + 1, at }, "a text edit keeps it scheduled at its time");
  await cron(w, NORMAL);
  assert.equal(row(id).status, "published");
  assert.deepEqual({ ...queued(id) }, { n: 1, msgs: 1 });
});

test("two posts due at the same instant publish once each, with one webhook each, in a stable order", async () => {
  const at = Date.now() - 60_000;
  const a = await schedule("tie-a", at);
  const b = await schedule("tie-b", at);
  await cron(w, NORMAL);
  await cron(w, NORMAL);
  for (const id of [a, b]) {
    assert.deepEqual({ ...row(id) }, { status: "published", version: 2, at }, `post ${id}`);
    assert.deepEqual({ ...queued(id) }, { n: 1, msgs: 1 }, `post ${id}: one post.published`);
  }
  // Same time: the later id first, the same on every surface and every read.
  const items = (await (await fetch(`${w.url}/feed.json`)).json()).items.map((i) => i.url);
  const order = items.filter((u) => u === `${ORIGIN}/tie-a` || u === `${ORIGIN}/tie-b`);
  assert.deepEqual(order, [`${ORIGIN}/tie-b`, `${ORIGIN}/tie-a`]);
  const home = await text("/");
  assert.ok(home.indexOf("Tie tie-b") >= 0 && home.indexOf("Tie tie-b") < home.indexOf("Tie tie-a"), "home: same order");
  const older = await text("/tie-b");
  assert.match(older, /href="[^"]*\/tie-a"/, "tie-b's neighbour is tie-a, not skipped over");
});

test("a reader request racing the cron publishes each due post once, with one webhook each", async () => {
  const at = Date.now() - 30_000;
  const ids = [await schedule("race-a", at), await schedule("race-b", at), await schedule("race-c", at)];
  await Promise.all([cron(w, NORMAL), text("/"), text("/feed.xml"), cron(w, NORMAL), text("/race-b")]);
  await cron(w, NORMAL);
  for (const id of ids) {
    assert.deepEqual({ ...row(id) }, { status: "published", version: 2, at }, `post ${id}`);
    assert.deepEqual({ ...queued(id) }, { n: 1, msgs: 1 }, `post ${id}: one post.published`);
  }
});

test("a publish batch that fails half-way publishes nothing and queues nothing; the next run does each once", async () => {
  const at = Date.now() - 10_000;
  const ids = [await schedule("half-a", at), await schedule("half-b", at)];
  // The batch flips each post, then queues its deliveries: without the queue table a queue
  // statement fails, and D1 must roll the whole batch back, posts included.
  w.exec("ALTER TABLE webhook_deliveries RENAME TO webhook_deliveries_off");
  try {
    await cron(w, NORMAL);
    // A reader request runs the same publish (pages/due.rs): it fails the same way.
    const page = await fetch(`${w.url}/`);
    const body = await page.text();
    assert.equal(page.status, 200, "the home page still serves");
    assert.match(body, /Tie tie-a/, "with the posts published before");
    assert.doesNotMatch(body, /Tie half-a/, "readers never saw it");
    for (const id of ids) assert.equal(row(id).status, "scheduled", `post ${id} after the reader's failed publish`);
  } finally {
    w.exec("ALTER TABLE webhook_deliveries_off RENAME TO webhook_deliveries");
  }
  for (const id of ids) {
    assert.deepEqual({ ...row(id) }, { status: "scheduled", version: 1, at }, `post ${id} not half published`);
    assert.deepEqual({ ...queued(id) }, { n: 0, msgs: 0 });
  }
  const failed = w.query("SELECT error_code FROM system_log WHERE kind = 'job.run' AND detail LIKE 'posts.publish_due%' AND error_code IS NOT NULL");
  assert.ok(failed.length >= 1, "the failed run is in the system log");

  await cron(w, NORMAL);
  await cron(w, NORMAL);
  for (const id of ids) {
    assert.deepEqual({ ...row(id) }, { status: "published", version: 2, at }, `post ${id}`);
    assert.deepEqual({ ...queued(id) }, { n: 1, msgs: 1 }, `post ${id}: one post.published`);
  }
});
