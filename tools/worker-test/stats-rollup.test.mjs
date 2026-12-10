// The nightly stats rollup and salt cleanup (crates/worker/src/stats, docs/ARCHITECTURE.md,
// Analytics): the cron reads finished days from the Analytics Engine SQL API (the loopback fake
// in stats-fake.mjs, fed synthetic points) and writes them to stats_daily.
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";

import { seedSample, startWorker } from "./harness.mjs";
import { startAeFake, wrapperSource } from "./stats-fake.mjs";
import { DAILY, assertWithinBudget, cron, gate, gateRuns, jobRuns, subrequests, withinBudget } from "./subreq.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const OUT = process.env.WORKER_TEST_OUT ?? join(ROOT, "target/worker-test");
const ACCOUNT = "0123456789abcdef0123456789abcdef";
const TOKEN = "test-read-token";
const MIN = 60_000;
const DAY = 86_400_000;
/** The finished day the window's first run (2026-11-28 00:22) rolls up first: 2026-11-27. */
const D = Date.UTC(2026, 10, 27);
/** The rollup window's first run: 2026-11-28 00:22 UTC (the daily run is 03:12). */
const ROLL = DAILY - 170 * MIN;
const iso = (t) => new Date(t).toISOString().slice(0, 10);

let w, fake, jobRunsSeen = 0;

before(async () => {
  fake = await startAeFake({ account: ACCOUNT, token: TOKEN, dataset: "plumblog_dev" });
  const dir = mkdtempSync(join(process.env.WORKER_TEST_RUN_DIR ?? tmpdir(), "plumblog-rollup-"));
  const main = join(dir, "stats-wrapper.mjs");
  writeFileSync(main, wrapperSource(join(OUT, "entry.mjs")));
  w = await startWorker({ main, vars: { STATS_ACCOUNT_ID: ACCOUNT, STATS_READ_TOKEN: TOKEN, PLUMBLOG_SITE_ID: "dev", PLUMBLOG_TEST_AE_URL: fake.url } });
  await seedSample(w);
  plugin(true);
  const lang = JSON.parse(w.query("SELECT value_json FROM settings WHERE key = 'site_lang'")[0]?.value_json ?? '"en"');
  assert.equal(lang, "en", "the sample's default language");
  const now = Date.now();
  for (const slug of ["stats-alpha", "stats-beta"]) {
    w.exec(
      "INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) " +
        `SELECT 'post', 0, 'en', '${slug}', 'published', ${now}, id, 'T', 'x', '<p>x</p>', ${now}, ${now} FROM users ORDER BY id LIMIT 1; ` +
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

const postId = (slug) => String(w.query(`SELECT id FROM posts WHERE slug = '${slug}'`)[0].id);
const plugin = (on) => w.exec(`INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', ${on ? 1 : 0}, 1) ON CONFLICT (id) DO UPDATE SET enabled = ${on ? 1 : 0}`);
const control = async (path, init) => assert.equal((await fetch(`${w.url}${path}`, init)).status, 200);
const inject = (points) => control("/__stats/ae", { method: "POST", body: JSON.stringify(points) });
const reset = async () => {
  await control("/__stats/ae", { method: "DELETE" });
  await control("/__stats/env?drop=");
  w.exec("DELETE FROM stats_daily");
  fake.requests.length = 0;
  fake.token = TOKEN;
  fake.status = 0;
  plugin(true);
};

/** Fires one cron run at `time` and waits for its wasm run's subrequest line, held to 50. */
async function run(time) {
  jobRunsSeen++;
  await cron(w, time);
  const r = await subrequests(w, jobRunsSeen);
  withinBudget(r, `run ${jobRunsSeen}`);
  return r;
}

const rows = (day) =>
  w
    .query(`SELECT kind, key, visitors, views, depth_views, reached_25, reached_50, reached_75, reached_100, engaged_ms_median FROM stats_daily WHERE day = '${day}' ORDER BY kind, key`)
    .map((r) => [r.kind, r.key, r.visitors, r.views, r.depth_views, r.reached_25, r.reached_50, r.reached_75, r.reached_100, r.engaged_ms_median]);
const siteDays = () => w.query("SELECT day FROM stats_daily WHERE kind = 'site' ORDER BY day").map((r) => r.day);

// Point builders, in stats.mjs's layout.
const view = (t, index, path, o = {}, si = 1) => ({
  t, si, index,
  blobs: ["view", path, "en", o.ch ?? "direct", o.ref ?? "", o.us ?? "", o.um ?? "", o.uc ?? "", o.cc ?? "VN", o.dev ?? "phone", o.os ?? "ios", o.br ?? "safari", o.q ?? "", ""],
  doubles: [0, 0, 0, 0, 0, o.zero ?? 0, 0],
});
const depth = (t, index, path, d0, d1, e) => ({ t, si: 1, index, blobs: ["depth", path, "", "", "", "", "", "", "", "", "", "", "", ""], doubles: [0, 0, d0, d1, e, 0, 0] });
const feed = (t, reader, subs) => ({ t, si: 1, index: `feed:${reader}`, blobs: ["feed", "/feed.xml", "", "", "", "", "", "", "", "", "", "", "", reader], doubles: [0, 0, 0, 0, 0, 0, subs] });
const B = { ch: "other", ref: "example.org", us: "news", um: "cpc", uc: "launch", cc: "DE", dev: "computer", os: "windows", br: "chrome" };
const BS = { cc: "DE", dev: "computer", os: "windows", br: "chrome" };
/** One day of three readers: A (phone), B (desktop, a campaign), C (one sampled view, interval 2, via an old URL). */
const dayOf = (t) => [
  view(t + 1000, "A", "/stats-alpha", { ch: "search", ref: "google.com" }),
  depth(t + 2000, "A", "/stats-alpha", 0, 100, 4000),
  view(t + 3000, "B", "/stats-alpha", B),
  depth(t + 4000, "B", "/stats-alpha", 0, 50, 2000),
  depth(t + 5000, "B", "/stats-alpha", 50, 100, 1000),
  view(t + 6000, "C", "/stats-old", { ch: "social", ref: "t.co", os: "android", br: "chrome" }, 2),
  view(t + 7000, "A", "/stats-beta"),
  view(t + 8000, "A", "/search", { q: "rust" }),
  view(t + 9000, "A", "/search", { q: "rust" }),
  view(t + 10_000, "B", "/search", { ...BS, q: "nothing", zero: 1 }),
  view(t + 11_000, "B", "/search", { ...BS, q: "nothing", zero: 1 }),
  view(t + 12_000, "B", "/search", { ...BS, q: "once" }),
  feed(t + 13_000, "Feedly", 5),
  feed(t + 14_000, "Feedly", 7),
  feed(t + 15_000, "other", 0),
];

test("the rollup run turns a day of points into its stats_daily rows; days without points get only the site row", async () => {
  await reset();
  // The day after (not finished yet) must not count.
  await inject([...dayOf(D), view(D + DAY + 5000, "A", "/stats-alpha")]);
  assert.deepEqual(rows(iso(D)), [], "no rows before the rollup");
  await run(ROLL);
  const [alpha, beta] = [postId("stats-alpha"), postId("stats-beta")];
  const c = (kind, key, visitors, views) => [kind, key, visitors, views, 0, 0, 0, 0, 0, null];
  const expected = [
    c("browser", "chrome", 2, 6), c("browser", "safari", 1, 4),
    c("channel", "direct", 2, 6), c("channel", "other", 1, 1), c("channel", "search", 1, 1), c("channel", "social", 1, 2),
    c("country", "DE", 1, 4), c("country", "VN", 2, 6),
    c("device", "computer", 1, 4), c("device", "phone", 2, 6),
    c("feed", "Feedly", 7, 2), c("feed", "other", 0, 1),
    c("lang", "en", 3, 10),
    c("os", "android", 1, 2), c("os", "ios", 1, 4), c("os", "windows", 1, 4),
    // stats-alpha: both views measured, each reached 100 % (B over two hides); median of 1, 2, 4 s.
    ["post", alpha, 2, 2, 2, 2, 2, 2, 2, 2000],
    // stats-beta: its own view and the sampled view of its old URL (interval 2).
    ["post", beta, 2, 3, 0, 0, 0, 0, 0, null],
    c("ref", "example.org", 1, 1), c("ref", "google.com", 1, 1), c("ref", "t.co", 1, 2),
    c("sampled", "", 0, 2),
    // "once" was searched once: only in (other).
    c("search", "(other)", 0, 1), c("search", "nothing", 1, 2), c("search", "rust", 1, 2),
    c("search_zero", "nothing", 1, 2),
    ["site", "", 3, 10, 2, 2, 2, 2, 2, 2000],
    c("utm_campaign", "launch", 1, 1), c("utm_medium", "cpc", 1, 1), c("utm_source", "news", 1, 1),
  ];
  assert.deepEqual(rows(iso(D)), expected);
  // The six earlier days had no points: marked done with zeros, nothing else.
  for (let k = 1; k <= 6; k++) assert.deepEqual(rows(iso(D - k * DAY)), [["site", "", 0, 0, 0, 0, 0, 0, 0, null]], iso(D - k * DAY));
  // One per-day points query, then the day's 15 queries; every count arrived as a string.
  assert.equal(fake.requests.length, 16);
  assert.ok(fake.requests.every((r) => r.status === 200), JSON.stringify(fake.requests.filter((r) => r.status !== 200)));
  assert.match(w.log(), /stats\.rollup days=1 empty=6 of 7/);
  assertWithinBudget(jobRuns(w, "stats.rollup"), "stats.rollup");
});

test("rolling a day up again replaces its rows, never adds to them", async () => {
  const before = rows(iso(D));
  assert.ok(before.length > 20);
  // Forget the day's done marker only: the next run computes it again.
  w.exec(`DELETE FROM stats_daily WHERE day = '${iso(D)}' AND kind = 'site'`);
  fake.requests.length = 0;
  await run(ROLL);
  assert.deepEqual(rows(iso(D)), before);
  assert.equal(fake.requests.length, 16);
  // Nothing missing now: the run reads D1 once and asks Analytics Engine nothing.
  fake.requests.length = 0;
  await run(ROLL);
  assert.equal(fake.requests.length, 0);
  assertWithinBudget(jobRuns(w, "stats.rollup"), "stats.rollup");
});

test("a back-fill covers the last 7 finished days only, newest first, as the budget allows", async () => {
  await reset();
  // Points 8 days back (outside the window) and on four of the seven days.
  const days = [8, 6, 4, 2, 1].map((k) => D + DAY - k * DAY);
  await inject(days.flatMap((t) => [view(t + 1000, "A", "/stats-alpha")]));
  // 00:22, the window's first run: the gate loads wasm (the read token is set).
  const first = ROLL;
  const gates = gateRuns(w).length;
  await run(first);
  assert.match((await gate(w, gates + 1)).why, /stats/);
  // Two days fit a run besides the gate and one delivery: the newest two; the three without
  // points are marked at once.
  assert.deepEqual(siteDays(), [iso(D - 6 * DAY), iso(D - DAY), iso(D - 4 * DAY), iso(D - 2 * DAY), iso(D)].sort());
  assert.match(w.log(), /stats\.rollup deferred 2 days: budget/);
  // No webhook listens for comments: the gate's query said so, the notice job never ran.
  assert.equal(jobRuns(w, "comments.notify").length, 0, "the notice job spends nothing on a site without a subscriber");
  await run(first + 10 * MIN);
  const all = Array.from({ length: 7 }, (_, k) => iso(D - k * DAY)).sort();
  assert.deepEqual(siteDays(), all, "every day of the window, none older");
  assert.equal(rows(iso(D - 7 * DAY)).length, 0, "8 days back is never rolled up");
  assert.deepEqual(rows(iso(D - 5 * DAY)).find((r) => r[0] === "post"), ["post", postId("stats-alpha"), 1, 1, 0, 0, 0, 0, 0, null]);
  // Nothing left: the gate still names the window (it reads nothing), and the wasm finds every
  // day done with its one D1 query, so no SQL API call.
  const asked = fake.requests.length;
  await cron(w, first + 20 * MIN);
  const third = await gate(w, gates + 3);
  assert.match(third.why, /stats/);
  await subrequests(w, ++jobRunsSeen);
  assert.equal(fake.requests.length, asked, "no SQL API call once every day is done");
  assert.deepEqual(siteDays(), all);
  assertWithinBudget(jobRuns(w, "stats.rollup"), "stats.rollup");
});

test("plugin off, a missing secret or a refused token: no rows, logged, and no SQL API call where it cannot work", async () => {
  await reset();
  await inject(dayOf(D));
  plugin(false);
  await run(ROLL);
  assert.deepEqual(siteDays(), []);
  assert.equal(fake.requests.length, 0);
  assert.match(w.log(), /stats\.rollup skipped: plugin off/);

  plugin(true);
  // Without the read token the cron gate never names the window, so the wasm may not run at
  // all (crongate.test.mjs); when another reason loads it, the rollup still skips.
  await control("/__stats/env?drop=STATS_READ_TOKEN");
  const gates = gateRuns(w).length;
  await cron(w, ROLL);
  const g = await gate(w, gates + 1);
  assert.ok(!g.why.split(",").includes("stats"), `the gate named the window without a token: ${g.why}`);
  if (!g.idle) await subrequests(w, ++jobRunsSeen);
  assert.deepEqual(siteDays(), []);
  assert.equal(fake.requests.length, 0);
  await control("/__stats/env?drop=STATS_ACCOUNT_ID");
  await run(ROLL);
  assert.deepEqual(siteDays(), []);
  assert.equal(fake.requests.length, 0);
  assert.match(w.log(), /stats\.rollup skipped: STATS_ACCOUNT_ID missing or malformed/);
  await control("/__stats/env?drop=");

  fake.token = "another-token";
  await run(ROLL);
  assert.deepEqual(siteDays(), [], "nothing marked done");
  assert.deepEqual(fake.requests.map((r) => r.status), [401], "stops at the first refusal");
  assert.match(w.log(), /stats\.rollup failed: stats\.token_rejected status=401/);
  assert.ok(!w.log().includes(TOKEN), "the token is never logged");

  fake.token = TOKEN;
  fake.status = 500;
  fake.requests.length = 0;
  await run(ROLL);
  assert.deepEqual(siteDays(), []);
  assert.match(w.log(), /stats\.rollup failed: stats\.sql_failed status=500 body="fake: failing on purpose"/);
  assertWithinBudget(jobRuns(w, "stats.rollup"), "stats.rollup");
});

test("the daily run deletes visitor salts older than today, two at most, and nothing else", async () => {
  await reset();
  const today = Date.now();
  const salt = (t) => `stats/salt/${iso(t)}`;
  const keys = [salt(today - 3 * DAY), salt(today - 2 * DAY), salt(today - DAY), salt(today), "stats/salt/not-a-day"];
  for (const k of keys) await control(`/__stats/r2?key=${encodeURIComponent(k)}`, { method: "PUT", body: "00".repeat(32) });
  const present = async () => {
    const out = [];
    for (const k of keys) if ((await fetch(`${w.url}/__stats/r2?key=${encodeURIComponent(k)}`)).status === 200) out.push(k);
    return out;
  };
  await run(DAILY);
  assert.deepEqual(await present(), keys.slice(2), "the two oldest");
  assert.match(w.log(), /stats\.salt_cleanup deleted=2 left=1/);
  await run(DAILY);
  assert.deepEqual(await present(), keys.slice(3), "today's and the odd key stay");
  assertWithinBudget(jobRuns(w, "stats.salt_cleanup"), "stats.salt_cleanup");
});
