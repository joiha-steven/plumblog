// Scheduled posts at their edges, through the real Worker and local D1. The promise
// (docs/ARCHITECTURE.md, scheduled posts): publishing flips the status and nothing else, so
// `published_at` stays the time the writer chose, however late the cron or a reader gets there.
// Covers: once in feeds, lists, tag page and sitemap; a cron that runs hours late, and twice;
// and the site-timezone day of times either side of local midnight.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { NORMAL, cron } from "./subreq.mjs";

const T = Date.now();
const HOUR = 3_600_000;
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const hash = createHash("sha256").update(TOKEN).digest("hex");
const ORIGIN = "https://blog.test";
let w;

before(async () => {
  w = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', '', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${hash}', 'owner', ${T}, NULL, NULL);
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"${ORIGIN}"', ${T});`,
  });
});
after(async () => {
  await w?.stop();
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
const count = (s, needle) => s.split(needle).length - 1;

/** Schedules a post; `at` is its time. A time already past is set in D1 afterwards, since the API refuses it. */
async function schedule(slug, at, extra = {}) {
  const future = Math.max(at, Date.now() + 3 * HOUR);
  const res = await api("POST", "/posts", { lang: "en", slug, title: `Edge ${slug}`, markdown: "Body", status: "scheduled", published_at: future, ...extra });
  assert.equal(res.status, 201, JSON.stringify(res.json));
  if (at !== future) w.exec(`UPDATE posts SET published_at = ${at} WHERE id = ${res.json.id}`);
  return res.json.id;
}
/** Every reader surface a post can show on, as text. */
async function surfaces() {
  return {
    atom: await text("/feed.xml"),
    rss: await text("/rss.xml"),
    json: (await (await fetch(`${w.url}/feed.json`)).json()).items,
    home: await text("/"),
    tag: await text("/tag/edge"),
    sitemap: await text("/sitemap.xml"),
  };
}

test("a scheduled post is on no surface before its time and on each exactly once after", async () => {
  const tag = (await api("POST", "/tags", { slug: "edge", name: "Edge" })).json;
  // Three hours ahead, so no reader request can publish it while the "before" checks run.
  const id = await schedule("edge-once", Date.now() + 3 * HOUR, { tags: [tag.id] });
  const url = `${ORIGIN}/edge-once`;
  const gone = async (when) => {
    const s = await surfaces();
    assert.equal(count(s.atom, url), 0, `${when}: feed.xml`);
    assert.equal(count(s.rss, url), 0, `${when}: rss.xml`);
    assert.equal(s.json.filter((i) => i.url === url).length, 0, `${when}: feed.json`);
    assert.doesNotMatch(s.home, /Edge edge-once/, `${when}: home`);
    assert.doesNotMatch(s.tag, /Edge edge-once/, `${when}: tag page`);
    assert.equal(count(s.sitemap, url), 0, `${when}: sitemap`);
  };
  await gone("before");
  await gone("before, from cache");
  assert.equal(row(id).status, "scheduled");

  // Its time comes; no page is read until the cron has run.
  w.exec(`UPDATE posts SET published_at = ${Date.now() - 1000} WHERE id = ${id}`);
  await cron(w, NORMAL);
  assert.equal(row(id).status, "published");
  const first = await surfaces();
  // A second run and more reads change nothing.
  await cron(w, NORMAL);
  await text("/");
  const again = await surfaces();
  for (const s of [first, again]) {
    assert.equal(count(s.atom, `<id>${url}</id>`), 1, "feed.xml entry");
    assert.equal(count(s.rss, `<link>${url}</link>`), 1, "rss.xml item");
    assert.equal(s.json.filter((i) => i.url === url).length, 1, "feed.json item");
    assert.match(s.home, /Edge edge-once/, "home");
    assert.match(s.tag, /Edge edge-once/, "tag page");
    assert.equal(count(s.sitemap, `<loc>${url}</loc>`), 1, "sitemap");
  }
  assert.equal(count(again.home, "Edge edge-once"), count(first.home, "Edge edge-once"), "home shows it as often as before");
  assert.equal(count(again.tag, "Edge edge-once"), count(first.tag, "Edge edge-once"), "tag page too");
});

test("a cron hours late, then again, publishes once and keeps the chosen time", async () => {
  const at = Date.now() - 5 * HOUR;
  const id = await schedule("edge-late", at);
  const before = row(id);
  assert.equal(before.status, "scheduled");
  await cron(w, NORMAL);
  await cron(w, NORMAL);
  const after = row(id);
  assert.deepEqual({ ...after }, { status: "published", version: before.version + 1, at }, "one publish, time untouched");
  const url = `${ORIGIN}/edge-late`;
  const s = await surfaces();
  assert.equal(count(s.atom, `<id>${url}</id>`), 1);
  assert.equal(count(s.rss, `<link>${url}</link>`), 1);
  const item = s.json.find((i) => i.url === url);
  assert.equal(new Date(item.date_published).getTime(), Math.floor(at / 1000) * 1000, "feed.json says the chosen time, not the run's");
  assert.equal(count(s.sitemap, `<loc>${url}</loc>`), 1);
  // Archive order follows the chosen time: it sits behind the post that went live at its time just now.
  const home = s.home;
  assert.ok(home.indexOf("Edge edge-once") < home.indexOf("Edge edge-late"), "listed by its chosen time");
});

test("a reader request past the time publishes it with no cron and keeps the chosen time", async () => {
  const at = Date.now() - 2 * HOUR;
  const id = await schedule("edge-request", at);
  assert.equal((await fetch(`${w.url}/edge-request`)).status, 200, "the first request publishes it");
  assert.deepEqual({ ...row(id) }, { status: "published", version: 2, at });
  await text("/");
  await cron(w, NORMAL);
  assert.deepEqual({ ...row(id) }, { status: "published", version: 2, at }, "a later cron run changes nothing");
  const item = (await surfaces()).json.find((i) => i.url === `${ORIGIN}/edge-request`);
  assert.equal(new Date(item.date_published).getTime(), Math.floor(at / 1000) * 1000);
});

test("posts either side of local midnight land on the site zone's day", async () => {
  // 2024-12-31 23:59:59 and 2025-01-01 00:00:00 in Ho Chi Minh City (+7).
  const before = Date.UTC(2024, 11, 31, 16, 59, 59);
  const after = Date.UTC(2024, 11, 31, 17, 0, 0);
  const a = await schedule("mid-before", before);
  const b = await schedule("mid-after", after);
  await cron(w, NORMAL);
  assert.equal(row(a).status, "published");
  assert.equal(row(b).status, "published");
  assert.equal((await api("PUT", "/settings/site_timezone", { value: "Asia/Ho_Chi_Minh" })).status, 204);

  const page = async (p) => ({ status: (await fetch(`${w.url}${p}`)).status, body: await text(p) });
  assert.match((await page("/mid-before")).body, /<time datetime="2024-12-31">/);
  assert.match((await page("/mid-after")).body, /<time datetime="2025-01-01">/);
  const y24 = await page("/archive/2024");
  const y25 = await page("/archive/2025");
  assert.equal(y24.status, 200);
  assert.equal(y25.status, 200);
  assert.match(y24.body, /Edge mid-before/);
  assert.doesNotMatch(y24.body, /Edge mid-after/);
  assert.match(y25.body, /Edge mid-after/);
  assert.doesNotMatch(y25.body, /Edge mid-before/);
  // The feed keeps the UTC instants.
  const rss = await text("/feed.xml");
  assert.match(rss, /2024-12-31T16:59:59Z/);
  assert.match(rss, /2024-12-31T17:00:00Z/);

  // In New York (-5) both are still the 31st.
  assert.equal((await api("PUT", "/settings/site_timezone", { value: "America/New_York" })).status, 204);
  const ny = await page("/archive/2024");
  assert.match(ny.body, /Edge mid-before/);
  assert.match(ny.body, /Edge mid-after/);
  assert.equal((await page("/archive/2025")).status, 404);
});
