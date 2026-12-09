// A scheduled post goes live on the first reader request after its time, with no cron run:
// site.next_due_at (kept by the triggers of migration 0039) sends that request past the page
// cache to publish it. Requests at once publish it once (the update is guarded by the post's
// version), and pages cached before the time do not hide it.
import assert from "node:assert/strict";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";

const DAY = 86_400_000;
const T = Date.now();
const SESSION = randomBytes(32).toString("base64url");
const sha256hex = (s) => createHash("sha256").update(s).digest("hex");
let w;

before(async () => {
  w = await startWorker();
  w.exec(`INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
      (101, 'so-olga', 'so-olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
    INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha256hex(SESSION)}', 101, ${T}, ${T + DAY});`);
});
after(async () => {
  await w?.stop();
});

async function schedule(slug, inMs) {
  const res = await fetch(`${w.url}/api/v1/posts`, {
    method: "POST",
    headers: { origin: w.url, cookie: `__Host-plumblog_session=${SESSION}`, "content-type": "application/json" },
    body: JSON.stringify({ lang: "en", slug, title: `On time ${slug}`, markdown: "Body", status: "scheduled", published_at: Date.now() + inMs, client_id: randomUUID() }),
  });
  const text = await res.text();
  assert.equal(res.status, 201, text);
  return JSON.parse(text);
}
const row = (id) => w.query(`SELECT status, version FROM posts WHERE id = ${id}`)[0];
const site = () => w.query("SELECT content_version AS v, next_due_at AS due FROM site WHERE id = 1")[0];
const home = () => fetch(`${w.url}/`).then((r) => r.text());
const until = (t) => new Promise((ok) => setTimeout(ok, Math.max(0, t - Date.now())));

test("a scheduled post shows on the first page view after its time, with no cron run", async () => {
  const p = await schedule("so-one", 2500);
  assert.equal(site().due, p.published_at, "next_due_at is the post's time");
  // Cache the home page while the post is still ahead.
  assert.doesNotMatch(await home(), /On time so-one/);
  assert.doesNotMatch(await home(), /On time so-one/, "a cached copy");
  const v = site().v;
  await until(p.published_at + 50);
  assert.match(await home(), /On time so-one/, "the first request after the time shows it");
  assert.equal(row(p.id).status, "published");
  assert.ok(site().v > v, "publishing moved the content version");
  assert.equal(site().due, null, "nothing else is due");
  assert.equal((await fetch(`${w.url}/so-one`)).status, 200);
});

test("three requests at once publish it once; the later post stays due", async () => {
  const p = await schedule("so-two", 2500);
  const later = await schedule("so-later", DAY);
  assert.equal(site().due, p.published_at, "the earliest time wins");
  const before = row(p.id).version;
  await until(p.published_at + 50);
  // Each runs the publish; a request that ends before another's publish commits may still show
  // the page from before, as any request that started before an edit landed.
  const pages = await Promise.all([home(), home(), fetch(`${w.url}/so-two`)]);
  assert.ok([200, 404].includes(pages[2].status), `${pages[2].status}`);
  assert.deepEqual({ ...row(p.id) }, { status: "published", version: before + 1 }, "one publish");
  assert.match(await home(), /On time so-two/, "every request after them shows it");
  assert.equal((await fetch(`${w.url}/so-two`)).status, 200);
  assert.equal(row(later.id).status, "scheduled");
  assert.equal(site().due, later.published_at, "next_due_at moves on to the later post");
});

test("a request before the time publishes nothing", async () => {
  const p = await schedule("so-early", DAY);
  await home();
  assert.equal(row(p.id).status, "scheduled");
});

test("a failing publish skips the cache once, then pages come from cache while it backs off", async () => {
  const p = await schedule("so-stuck", 2500);
  // The JS entry answers a cache hit itself (x-plumblog-entry: js); wasm answers what it skips.
  const cache = async () => (await fetch(`${w.url}/`)).headers.get("x-plumblog-entry");
  await home();
  assert.equal(await cache(), "js", "the home page is cached before the time");
  // publish_job lists webhooks before it publishes: without the table every run fails.
  w.exec("ALTER TABLE webhooks RENAME TO webhooks_off");
  try {
    await until(p.published_at + 50);
    assert.equal(await cache(), null, "the first request after the time goes to wasm to publish");
    assert.equal(row(p.id).status, "scheduled", "the publish failed");
    assert.equal(await cache(), "js", "while the retry backs off, pages come from cache");
    assert.equal(await cache(), "js", "and again");
  } finally {
    w.exec("ALTER TABLE webhooks_off RENAME TO webhooks");
  }
  // The retry after the backoff (pages::due RETRY_MS, 10 s) publishes it.
  await until(p.published_at + 10_200);
  assert.match(await home(), /On time so-stuck/, "the retry publishes it");
  assert.equal(row(p.id).status, "published");
});
