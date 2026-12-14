// The analytics reads, GET /api/v1/stats and /stats/posts/{id} (crates/worker/src/stats/read.rs,
// docs/ARCHITECTURE.md, Analytics) on the real Worker: finished days from stats_daily (D1), today
// and an unrolled yesterday live from the Analytics Engine SQL API (the loopback fake in
// stats-fake.mjs, fed synthetic points), cached in the Cache API.
//
// The clock is moved to noon of a different UTC day per test (`at(k)`, k days from now, 3 apart),
// so the Cache API entries of one test (keyed by day) never answer another's.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";

import * as gen from "../../web/admin/src/api/model.gen.ts";
import { checkShape } from "../shape-check.mjs";
import { seedSample, startWorker } from "./harness.mjs";
import { startAeFake, wrapperSource } from "./stats-fake.mjs";

const { SHAPES, ...rest } = gen;
const lists = Object.fromEntries(Object.entries(rest).filter(([, v]) => Array.isArray(v)));
const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const OUT = process.env.WORKER_TEST_OUT ?? join(ROOT, "target/worker-test");
const ACCOUNT = "0123456789abcdef0123456789abcdef";
const TOKEN = "test-read-token";
// The read token from before #908: used only while CLOUDFLARE_TOKEN is absent.
const OLD_TOKEN = "test-old-read-token";
const MIN = 60_000;
const DAY = 86_400_000;
const COOKIE = "__Host-plumblog_session";
const T = Date.now();
const sha = (s) => createHash("sha256").update(s).digest("hex");
const plb = () => `plb_${randomBytes(32).toString("base64url")}`;
const SESSION = { owner: randomBytes(32).toString("base64url"), writer: randomBytes(32).toString("base64url") };
const TOK = { read: plb(), writerRead: plb() };
const iso = (t) => new Date(t).toISOString().slice(0, 10);
const midnight = Date.UTC(...new Date(T).toISOString().slice(0, 10).split("-").map((x, i) => (i === 1 ? +x - 1 : +x)));
/** Noon UTC, `k` days from today: the Worker's "now" in a test. */
const at = (k) => midnight + k * DAY + 12 * 60 * MIN;

let w, fake;

before(async () => {
  fake = await startAeFake({ account: ACCOUNT, token: TOKEN, dataset: "plumblog_dev" });
  const dir = mkdtempSync(join(process.env.WORKER_TEST_RUN_DIR ?? tmpdir(), "plumblog-statsread-"));
  const main = join(dir, "stats-wrapper.mjs");
  writeFileSync(main, wrapperSource(join(OUT, "entry.mjs")));
  w = await startWorker({ main, vars: { STATS_ACCOUNT_ID: ACCOUNT, CLOUDFLARE_TOKEN: TOKEN, STATS_READ_TOKEN: OLD_TOKEN, PLUMBLOG_SITE_ID: "dev", PLUMBLOG_TEST_AE_URL: fake.url } });
  await seedSample(w);
  const now = Date.now();
  w.exec(
    `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
       (901, 'stat-owner', 'stat-owner', 'Olga', 'owner', NULL, NULL, ${now}, ${now}),
       (902, 'stat-writer', 'stat-writer', 'Will', 'writer', NULL, NULL, ${now}, ${now});
     INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
       ('${sha(SESSION.owner)}', 901, ${now}, ${now + 29 * DAY}), ('${sha(SESSION.writer)}', 902, ${now}, ${now + 29 * DAY});
     INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
       (911, 901, 'reader', '${sha(TOK.read)}', 'read', ${now}, NULL, NULL),
       (912, 902, 'will reads', '${sha(TOK.writerRead)}', 'read', ${now}, NULL, NULL);`,
  );
  for (const slug of ["stats-alpha", "stats-beta"]) {
    w.exec(
      "INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) " +
        `VALUES ('post', 0, 'en', '${slug}', 'published', ${now}, 901, 'Title ${slug}', 'x', '<p>x</p>', ${now}, ${now}); ` +
        `UPDATE posts SET translation_group = id WHERE slug = '${slug}';`,
    );
  }
  // stats-beta was renamed from stats-old: its old URL's views count for it.
  w.exec(`INSERT INTO redirects (from_path, to_path, created_at) VALUES ('/en/stats-old', '/en/stats-beta', ${now})`);
});
after(async () => {
  await w?.stop();
  await fake?.close();
});

const postId = (slug) => Number(w.query(`SELECT id FROM posts WHERE slug = '${slug}'`)[0].id);
const plugin = (on) => w.exec(`INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', ${on ? 1 : 0}, 1) ON CONFLICT (id) DO UPDATE SET enabled = ${on ? 1 : 0}`);
const control = async (path, init) => assert.equal((await fetch(`${w.url}${path}`, init)).status, 200);
const inject = (points) => control("/__stats/ae", { method: "POST", body: JSON.stringify(points) });
/** A clean slate for a test whose "now" is `at(k)`. */
async function fresh(k) {
  await control("/__stats/ae", { method: "DELETE" });
  await control("/__stats/env?drop=");
  await control(`/__stats/clock?wasm=1&shift=${at(k) - Date.now()}`);
  w.exec("DELETE FROM stats_daily");
  fake.requests.length = 0;
  fake.token = TOKEN;
  fake.status = 0;
  plugin(true);
  return (d) => iso(at(k) + d * DAY); // The day `d` days from the test's today.
}

const AS_OWNER = { cookie: SESSION.owner };
async function get(path, as = AS_OWNER, extra = {}) {
  const h = { ...extra };
  if (as.cookie) h.cookie = `${COOKIE}=${as.cookie}`;
  if (as.bearer) h.authorization = `Bearer ${as.bearer}`;
  const res = await fetch(w.url + path, { headers: h });
  const text = await res.text();
  return { status: res.status, text, json: text ? JSON.parse(text) : null, calls: res.headers.has("x-test-calls") ? JSON.parse(res.headers.get("x-test-calls")) : null };
}
const stats = (query = "") => get(`/api/v1/stats${query}`);
const ok = async (r, shape = "stats_report") => {
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(checkShape(SHAPES, lists, shape, r.json), [], r.text);
  return r.json;
};
const aeCalls = () => fake.requests.length;
const sqls = () => fake.requests.map((r) => r.sql);

// Stored rows, in stats_daily's column order.
const put = (day, kind, key, { v = 0, views = 0, depth = 0, r = [0, 0, 0, 0], m = null } = {}) =>
  w.exec(`INSERT INTO stats_daily VALUES ('${day}', '${kind}', '${key}', ${v}, ${views}, ${depth}, ${r.join(", ")}, ${m ?? "NULL"})`);
/** The "day done" marker: a site row (zeros unless given). */
const done = (day, o) => put(day, "site", "", o);
// Points in stats.mjs's layout. nv / np: the "first view today" flags (site, post).
const view = (t, index, path, o = {}) => ({
  t, si: o.si ?? 1, index,
  blobs: ["view", path, "en", o.ch ?? "direct", o.ref ?? "", "", "", "", o.cc ?? "VN", o.dev ?? "phone", "ios", "safari", "", ""],
  doubles: [o.nv ?? 0, o.np ?? 0, 0, 0, 0, 0, 0],
});
const depth = (t, index, path, d0, d1, e) => ({ t, si: 1, index, blobs: ["depth", path, "", "", "", "", "", "", "", "", "", "", "", ""], doubles: [0, 0, d0, d1, e, 0, 0] });

test("a range: stored days from D1 plus today live, the period before it, the readers of the last 5 minutes", async () => {
  const day = await fresh(2);
  const now = at(2);
  const [alpha, beta] = [postId("stats-alpha"), postId("stats-beta")];
  done(day(-6), { v: 3, views: 6, depth: 4, r: [3, 2, 1, 1], m: 2000 });
  for (const d of [-5, -3, -2]) done(day(d));
  done(day(-4), { v: 5, views: 10, depth: 6, r: [5, 4, 3, 2], m: 4000 });
  done(day(-1), { v: 2, views: 3, depth: 1, r: [1, 1, 0, 0], m: 6000 });
  put(day(-6), "channel", "direct", { v: 3, views: 4 });
  put(day(-6), "channel", "search", { v: 2, views: 2 });
  put(day(-4), "channel", "direct", { v: 1, views: 5 });
  put(day(-4), "channel", "(other)", { views: 3 });
  put(day(-6), "post", alpha, { v: 3, views: 4, depth: 3, r: [0, 0, 0, 1] });
  put(day(-4), "post", beta, { v: 2, views: 6 });
  // The period before: seven days, one with figures.
  for (let d = -13; d <= -7; d++) done(day(d), d === -10 ? { v: 4, views: 8, depth: 2, r: [2, 1, 0, 0], m: 1000 } : {});
  // Today: three readers; A and B within the last 5 minutes, C 8 minutes ago.
  await inject([
    view(now - 2 * MIN, "A", "/stats-alpha", { ch: "search", ref: "google.com", nv: 1, np: 1 }),
    depth(now - 2 * MIN + 1000, "A", "/stats-alpha", 0, 100, 4000),
    view(now - 4 * MIN, "B", "/stats-beta", { nv: 1, np: 1 }),
    view(now - 8 * MIN, "C", "/stats-alpha", { ch: "search", nv: 1, np: 1 }),
  ]);
  const r = await ok(await stats());
  assert.deepEqual([r.plugin_on, r.connected, r.from, r.to, r.prev_from, r.prev_to], [true, true, day(-6), day(0), day(-13), day(-7)]);
  assert.deepEqual(r.totals, { visitors: 13, views: 22, depth_views: 12, reached_25: 10, reached_50: 8, reached_75: 5, reached_100: 4, engaged_ms_median: 4000 });
  assert.deepEqual(r.prev_totals, { visitors: 4, views: 8, depth_views: 2, reached_25: 2, reached_50: 1, reached_75: 0, reached_100: 0, engaged_ms_median: 1000 });
  assert.deepEqual(r.days.map((d) => d.day), [-6, -5, -4, -3, -2, -1, 0].map(day));
  assert.deepEqual(r.days.map((d) => d.final), [true, true, true, true, true, true, false], "today is an estimate");
  assert.deepEqual(r.days.map((d) => d.views), [6, 0, 10, 0, 0, 3, 3]);
  assert.deepEqual(r.days.at(-1), { day: day(0), visitors: 3, views: 3, final: false });
  assert.deepEqual(r.posts.map((p) => [p.id, p.views, p.visitors]), [[beta, 7, 3], [alpha, 6, 5]]);
  assert.equal(r.posts[0].title, "Title stats-beta");
  assert.deepEqual(r.posts[1], { id: alpha, title: "Title stats-alpha", views: 6, visitors: 5, depth_views: 4, reached_100: 2 });
  assert.deepEqual(r.breakdowns.channel, [
    { key: "direct", views: 10, visitors: 5 },
    { key: "search", views: 4, visitors: 4 },
    { key: "(other)", views: 3, visitors: null },
  ]);
  assert.deepEqual(r.breakdowns.ref, [{ key: "google.com", views: 1, visitors: 1 }]);
  assert.deepEqual(r.breakdowns.feed, []);
  assert.deepEqual(r.live, { visitors_5m: 2 });
  assert.deepEqual([r.approximate, r.estimate, r.pending_days, r.error], [false, true, [], null]);
  // Today's 15 queries and the last-5-minutes count; nothing for the stored days.
  assert.equal(aeCalls(), 16);
  assert.ok(fake.requests.every((q) => q.status === 200));
  assert.ok(sqls().some((s) => s.includes("sum(double1 * _sample_interval) AS visitors")), "today counts first views");
});

test("a second call within 5 minutes asks Analytics Engine nothing; a failed answer is never kept", async () => {
  const day = await fresh(5);
  const now = at(5);
  for (let d = -6; d <= -1; d++) done(day(d), { v: 1, views: 1 });
  await inject([view(now - MIN, "A", "/stats-alpha", { nv: 1, np: 1 })]);
  // The first call fails (every answer 500): nothing may be cached from it.
  fake.status = 500;
  const bad = await ok(await stats());
  assert.equal(bad.error, "stats.sql_failed");
  fake.status = 0;
  fake.requests.length = 0;
  const first = await ok(await stats());
  assert.equal(first.error, null);
  assert.equal(aeCalls(), 16, "the failure left nothing in the cache");
  fake.requests.length = 0;
  const again = await ok(await stats());
  assert.equal(aeCalls(), 0, "today and the live count come from the Cache API");
  assert.deepEqual(again, first);
  // Another range ending today shares today's cached rows.
  const narrow = await ok(await stats(`?from=${day(-1)}`));
  assert.equal(aeCalls(), 0);
  assert.equal(narrow.totals.views, 2);
});

test("yesterday, until the nightly run rolls it up, is pending: it is never computed live", async () => {
  const day = await fresh(8);
  const t = at(8) - DAY;
  for (const d of [-3, -2]) done(day(d), { v: 1, views: 1 });
  // -4 and -5 have no rows at all (the run has not reached them), yesterday has points.
  await inject([view(t + MIN, "A", "/stats-alpha"), view(t + 2 * MIN, "B", "/stats-alpha"), depth(t + 4 * MIN, "A", "/stats-alpha", 0, 50, 1000)]);
  const r = await ok(await stats(`?from=${day(-5)}&to=${day(0)}`));
  assert.deepEqual(r.days.map((d) => [d.visitors, d.views, d.final]), [[0, 0, false], [0, 0, false], [1, 1, true], [1, 1, true], [0, 0, false], [0, 0, false]]);
  assert.deepEqual(r.pending_days, [day(-5), day(-4), day(-1)]);
  assert.equal(r.estimate, true);
  assert.equal(r.totals.visitors, 2);
  // Today's 15 queries and the 5-minute count; none for yesterday.
  assert.equal(aeCalls(), 16);
  assert.ok(!sqls().some((s) => s.includes(`toDateTime('${day(-1)} 00:00:00')`)));
  // Once rolled up, the stored row answers.
  done(day(-1), { v: 2, views: 3 });
  fake.requests.length = 0;
  const rolled = await ok(await stats(`?from=${day(-2)}&to=${day(-1)}`));
  assert.equal(aeCalls(), 0);
  assert.deepEqual(rolled.days.map((d) => d.final), [true, true]);
  assert.deepEqual([rolled.live, rolled.estimate, rolled.pending_days], [null, false, []]);
});

test("plugin off or no secrets: no Analytics Engine call at all, the stored days still answer", async () => {
  const day = await fresh(11);
  done(day(-3), { v: 2, views: 5 });
  await inject([view(at(11) - MIN, "A", "/stats-alpha", { nv: 1 })]);
  plugin(false);
  let r = await ok(await stats(`?from=${day(-3)}&to=${day(-1)}`));
  assert.deepEqual([r.plugin_on, r.connected, r.live, r.estimate, r.error], [false, true, null, false, null]);
  assert.equal(r.totals.views, 5);
  assert.deepEqual(r.pending_days, [day(-2), day(-1)]);
  r = await ok(await stats());
  assert.equal(r.live, null, "no live readers with the plugin off");
  plugin(true);
  for (const name of ["CLOUDFLARE_TOKEN,STATS_READ_TOKEN", "STATS_ACCOUNT_ID"]) {
    await control(`/__stats/env?drop=${name}`);
    r = await ok(await stats());
    assert.deepEqual([r.plugin_on, r.connected, r.live, r.estimate, r.error], [true, false, null, false, null], name);
    assert.equal(r.totals.views, 5);
  }
  assert.equal(aeCalls(), 0);
  // The post answer says the same and reads no sources.
  const p = await ok(await get(`/api/v1/stats/posts/${postId("stats-alpha")}`), "stats_post_report");
  assert.deepEqual([p.connected, p.detail_since, p.breakdowns.channel], [false, null, []]);
  assert.equal(aeCalls(), 0);
  // A blog from before #908: the old read token stands in while the one token is absent.
  await control("/__stats/env?drop=CLOUDFLARE_TOKEN");
  fake.token = OLD_TOKEN;
  r = await ok(await stats());
  assert.deepEqual([r.connected, r.error], [true, null]);
  await control("/__stats/env?drop=");
  fake.token = TOKEN;
});

test("Analytics Engine failing: the answer carries error, the stored part is whole, the first failure ends the live part", async () => {
  const day = await fresh(14);
  done(day(-2), { v: 2, views: 5 });
  fake.status = 500;
  let r = await ok(await stats(`?from=${day(-2)}`));
  assert.equal(r.error, "stats.sql_failed");
  assert.equal(r.totals.views, 5);
  assert.deepEqual([r.live, r.estimate], [null, false]);
  assert.equal(aeCalls(), 1, "stops at the first failure");
  assert.match(w.log(), /stats\.read day=.* failed: stats\.sql_failed status=500/);
  fake.status = 0;
  fake.token = "another-token";
  fake.requests.length = 0;
  r = await ok(await stats(`?from=${day(-2)}`));
  assert.equal(r.error, "stats.token_rejected");
  assert.equal(r.totals.views, 5);
  assert.equal(aeCalls(), 1);
  assert.ok(!w.log().includes(TOKEN) && !w.log().includes(OLD_TOKEN), "the token is never logged");
});

test("a range that ends before today asks Analytics Engine nothing; an unrolled yesterday is pending", async () => {
  const day = await fresh(17);
  for (let d = -6; d <= -2; d++) done(day(d), { v: 1, views: 2 });
  await inject([view(at(17) - DAY + MIN, "A", "/stats-alpha")]);
  const r = await ok(await stats(`?from=${day(-6)}&to=${day(-1)}`));
  assert.deepEqual([r.live, r.estimate, r.pending_days, r.error], [null, false, [day(-1)], null]);
  assert.deepEqual(r.days.at(-1), { day: day(-1), visitors: 0, views: 0, final: false });
  assert.equal(aeCalls(), 0);
});

test("sampled days mark the answer approximate, stored or live", async () => {
  const day = await fresh(20);
  done(day(-2), { v: 1, views: 4 });
  put(day(-2), "sampled", "", { views: 3 });
  const stored = await ok(await stats(`?from=${day(-2)}&to=${day(-1)}`));
  assert.equal(stored.approximate, true);
  assert.equal((await ok(await stats(`?from=${day(-4)}&to=${day(-3)}`))).approximate, false, "not in the range");
  await inject([view(at(20) - MIN, "A", "/stats-alpha", { si: 2 })]);
  const live = await ok(await stats(`?from=${day(0)}`));
  assert.equal(live.approximate, true);
  assert.deepEqual(live.days.at(-1), { day: day(0), visitors: 0, views: 2, final: false });
});

test("one post: its stored days, today and the old URL's views, and where its readers came from", async () => {
  const day = await fresh(23);
  const now = at(23);
  const [alpha, beta] = [postId("stats-alpha"), postId("stats-beta")];
  for (let d = -6; d <= -1; d++) done(day(d));
  put(day(-4), "post", beta, { v: 2, views: 6, depth: 2, r: [2, 2, 1, 1], m: 3000 });
  put(day(-4), "post", alpha, { v: 9, views: 9 });
  put(day(-10), "post", beta, { v: 1, views: 1 });
  for (let d = -13; d <= -7; d++) done(day(d));
  await inject([
    view(now - 3 * MIN, "B", "/stats-beta", { ch: "direct", cc: "VN", nv: 1, np: 1 }),
    view(now - 2 * MIN, "D", "/stats-old", { ch: "social", cc: "JP", nv: 1, np: 1 }),
    view(now - MIN, "E", "/stats-alpha", { ch: "search", cc: "DE", nv: 1, np: 1 }),
    // 100 days ago: outside what the dataset keeps for the sources.
    view(now - 100 * DAY, "F", "/stats-beta", { ch: "other" }),
  ]);
  const r = await ok(await get(`/api/v1/stats/posts/${beta}`), "stats_post_report");
  assert.deepEqual(r.post, { id: beta, title: "Title stats-beta" });
  assert.deepEqual(r.totals, { visitors: 4, views: 8, depth_views: 2, reached_25: 2, reached_50: 2, reached_75: 1, reached_100: 1, engaged_ms_median: 3000 });
  assert.deepEqual(r.prev_totals.views, 1);
  assert.deepEqual(r.days.map((d) => d.views), [0, 0, 6, 0, 0, 0, 2]);
  assert.deepEqual(r.days.at(-1), { day: day(0), visitors: 2, views: 2, final: false });
  assert.deepEqual(r.breakdowns.channel, [{ key: "direct", views: 1, visitors: 1 }, { key: "social", views: 1, visitors: 1 }]);
  assert.deepEqual(r.breakdowns.country, [{ key: "JP", views: 1, visitors: 1 }, { key: "VN", views: 1, visitors: 1 }]);
  assert.deepEqual(r.breakdowns.device, [{ key: "phone", views: 2, visitors: 2 }]);
  assert.deepEqual([r.detail_since, r.estimate, r.pending_days, r.error], [day(-6), true, [], null]);
  // Today's 15 queries, then one per source.
  assert.equal(aeCalls(), 19);
  assert.ok(sqls().some((s) => s.includes("(blob2 = '/en/stats-beta' OR blob2 = '/stats-beta' OR blob2 = '/en/stats-old' OR blob2 = '/stats-old')")), "the post's paths and the old URL");
  // The same call again, and the 400-day call: sources clipped to 90 days, today cached.
  fake.requests.length = 0;
  await ok(await get(`/api/v1/stats/posts/${beta}`), "stats_post_report");
  assert.equal(aeCalls(), 0);
  const long = await ok(await get(`/api/v1/stats/posts/${beta}?from=${day(-399)}`), "stats_post_report");
  assert.equal(long.detail_since, day(-89));
  assert.equal(aeCalls(), 4, "four sources for the new range, today from the cache");
  assert.ok(sqls().every((s) => s.includes(`toDateTime('${day(-89)} 00:00:00')`)));
  assert.deepEqual(long.breakdowns.channel.map((b) => b.key), ["direct", "social"], "the view 100 days ago is not read");
  assert.equal(long.totals.views, 9, "the stored days cover the whole range");
  // An unknown post is 404, a bad id too.
  for (const id of [999999, "abc"]) {
    const missing = await get(`/api/v1/stats/posts/${id}`);
    assert.equal(missing.status, 404, missing.text);
  }
});

test("every signed-in caller may read: owner, writer, read tokens; an anonymous one may not", async () => {
  const day = await fresh(26);
  plugin(false);
  done(day(-1), { v: 1, views: 2 });
  const id = postId("stats-alpha");
  for (const as of [AS_OWNER, { cookie: SESSION.writer }, { bearer: TOK.read }, { bearer: TOK.writerRead }]) {
    const r = await ok(await get(`/api/v1/stats?from=${day(-1)}&to=${day(-1)}`, as));
    assert.equal(r.totals.views, 2);
    await ok(await get(`/api/v1/stats/posts/${id}?from=${day(-1)}&to=${day(-1)}`, as), "stats_post_report");
  }
  for (const path of ["/api/v1/stats", `/api/v1/stats/posts/${id}`]) {
    const r = await get(path, {});
    assert.deepEqual([r.status, r.json], [401, { error: "auth.unauthenticated" }]);
  }
  assert.equal(aeCalls(), 0);
});

test("bad input is 400 input.invalid naming the field, with no Analytics Engine call", async () => {
  const day = await fresh(29);
  const bad = async (query, field, path = "/api/v1/stats") => {
    const r = await get(`${path}${query}`);
    assert.deepEqual([r.status, r.json], [400, { error: "input.invalid", field }], `${query}: ${r.text}`);
  };
  await bad("?from=2026-12-1", "from");
  await bad("?from=nope", "from");
  await bad(`?to=${day(0)}T00:00:00`, "to");
  await bad(`?from=${day(-3)}%2000:00:00`, "from");
  await bad("?from=2026-02-30", "from");
  await bad(`?to=${day(1)}`, "to");
  await bad(`?from=${day(-1)}&to=${day(-2)}`, "from");
  await bad(`?from=${day(-400)}&to=${day(0)}`, "from");
  await bad("?other=1", "other");
  await bad("?from=x", "from", `/api/v1/stats/posts/${postId("stats-alpha")}`);
  assert.equal(aeCalls(), 0);
  // 400 days exactly is fine, as is a single day.
  assert.equal((await ok(await stats(`?from=${day(-399)}&to=${day(0)}`))).days.length, 400);
  assert.equal((await ok(await stats(`?from=${day(0)}&to=${day(0)}`))).days.length, 1);
  assert.equal(
    (await ok(await stats(`?from=${day(0)}&to=${day(0)}`))).prev_from,
    day(-1),
  );
});

// Held to the budgets in crates/worker/src/stats/read.rs (SITE_BUDGET, POST_BUDGET), exactly.
test("a cold call stays within its budget of subrequests (D1, Cache API and fetch together)", async () => {
  const day = await fresh(32);
  const now = at(32);
  done(day(-3), { v: 1, views: 1 });
  await inject([view(now - MIN, "A", "/stats-beta", { nv: 1, np: 1 }), view(now - 2 * MIN, "B", "/stats-old", { nv: 1, np: 1 })]);
  const counted = () => [...w.log().matchAll(/stats\.read\.subrequests (\w+) counted=(\d+) budgeted=(\d+)/g)].map((m) => [m[1], Number(m[2]), Number(m[3])]);
  const seen = counted().length;
  await ok(await stats(`?from=${day(-3)}`));
  const later = await fresh(35);
  done(later(-3), { v: 1, views: 1 });
  await inject([view(at(35) - MIN, "A", "/stats-beta", { nv: 1, np: 1 }), view(at(35) - 2 * MIN, "B", "/stats-old", { nv: 1, np: 1 })]);
  await ok(await get(`/api/v1/stats/posts/${postId("stats-beta")}?from=${later(-3)}`), "stats_post_report");
  const [site, post] = counted().slice(seen);
  assert.deepEqual(site, ["site", 27, 27], "counted equals budgeted");
  assert.deepEqual(post, ["post", 30, 30]);
  // The site read cached today's rows: a post read after it skips their 18 calls and the cache write.
  const warm = await fresh(38);
  await inject([view(at(38) - MIN, "A", "/stats-beta", { nv: 1, np: 1 })]);
  await ok(await stats(`?from=${warm(-3)}`));
  await ok(await get(`/api/v1/stats/posts/${postId("stats-beta")}?from=${warm(-3)}`), "stats_post_report");
  const again = counted().slice(seen)[3];
  assert.ok(again[1] <= 30 - 18, `post after site: ${again[1]}`);
});

test("a day older than the rollup's back-fill is unrecorded, not pending; a deleted post has a null title", async () => {
  const day = await fresh(41);
  done(day(-3), { v: 1, views: 4 });
  put(day(-3), "post", "987654", { v: 1, views: 4 });
  const r = await ok(await stats(`?from=${day(-10)}&to=${day(-1)}`));
  assert.deepEqual(r.unrecorded_days, [day(-10), day(-9), day(-8)]);
  assert.deepEqual(r.pending_days, [day(-7), day(-6), day(-5), day(-4), day(-2), day(-1)]);
  assert.deepEqual([r.posts[0].id, r.posts[0].title], [987654, null]);
});

test("the days before the range that have no numbers are named too, so a change against them can say it is not like with like", async () => {
  const day = await fresh(44);
  done(day(-2), { v: 1, views: 4 });
  done(day(-5), { v: 1, views: 4 });
  // Range -3..-1: the days before are -6..-4; only -5 has a row. All three are inside the back-fill window.
  const r = await ok(await stats(`?from=${day(-3)}&to=${day(-1)}`));
  assert.deepEqual([r.prev_from, r.prev_to], [day(-6), day(-4)]);
  assert.deepEqual(r.prev_pending_days, [day(-6), day(-4)]);
  assert.deepEqual(r.prev_unrecorded_days, []);
  // A longer range reaches past the back-fill: the old days are unrecorded, not pending.
  const long = await ok(await stats(`?from=${day(-10)}&to=${day(-1)}`));
  assert.deepEqual(long.prev_unrecorded_days, Array.from({ length: 10 }, (_, i) => day(-20 + i)));
  assert.deepEqual(long.prev_pending_days, []);
  // The same on a post's report.
  const post = await ok(await get(`/api/v1/stats/posts/${postId("stats-beta")}?from=${day(-3)}&to=${day(-1)}`), "stats_post_report");
  assert.deepEqual(post.prev_pending_days, [day(-6), day(-4)]);
});
