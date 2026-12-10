// Every cron job that fails tells the owner: one `job.run` system-log row with an error code
// (cron-failure.test.mjs does it for the publish job), not only a Worker log line. Each job is
// made to fail on its own, the run still does its other work, and the failing job stays inside
// its subrequest budget with the log write counted. Success writes no row (it would flood the
// log every day).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";

import { makeKey, startFake } from "./fake-update.mjs";
import { startWorker } from "./harness.mjs";
import { themeDoc } from "./package-theme.mjs";
import { startAeFake, wrapperSource } from "./stats-fake.mjs";
import { DAILY, assertWithinBudget, cron, duePosts, jobRuns, subrequests, withinBudget } from "./subreq.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const OUT = process.env.WORKER_TEST_OUT ?? join(ROOT, "target/worker-test");
const ACCOUNT = "0123456789abcdef0123456789abcdef";
const TOKEN = "test-read-token";
const DAY = 86_400_000;
const MIN = 60_000;
/** The rollup window's first run: 00:22 UTC of the day whose daily run is DAILY. */
const ROLL = DAILY - 170 * MIN;
const T = Date.now();
const owner = `plb_${randomBytes(32).toString("base64url")}`;
const sha = (b) => createHash("sha256").update(b).digest("hex");
const CODE = /^[a-z_]+(\.[a-z_]+)*$/;

let w, fake, publisher, bare, updates;
let runs = 0;
let day = 0;

before(async () => {
  fake = await startAeFake({ account: ACCOUNT, token: TOKEN, dataset: "plumblog_dev" });
  updates = await startFake();
  publisher = createServer((_req, res) => res.writeHead(404).end("no"));
  await new Promise((ok) => publisher.listen(0, "127.0.0.1", ok));
  const dir = mkdtempSync(join(process.env.WORKER_TEST_RUN_DIR ?? tmpdir(), "plumblog-jobfail-"));
  const main = join(dir, "stats-wrapper.mjs");
  writeFileSync(main, wrapperSource(join(OUT, "entry.mjs")));
  w = await startWorker({
    main,
    seedSql: [
      `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});`,
      `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 'boss', '${sha(owner)}', 'owner', ${T}, NULL, NULL);`,
      `INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', 1, 1);`,
    ].join("\n"),
    vars: {
      STATS_ACCOUNT_ID: ACCOUNT,
      STATS_READ_TOKEN: TOKEN,
      PLUMBLOG_SITE_ID: "dev",
      PLUMBLOG_TEST_AE_URL: fake.url,
      PLUMBLOG_TEST_UPDATE_BASE: updates.url,
      PLUMBLOG_TEST_RELEASE_KEY: makeKey().pub,
      PLUMBLOG_TEST_PACKAGE_BASE: `http://127.0.0.1:${publisher.address().port}`,
    },
  });
  const res = await fetch(`${w.url}/api/v1/packages/themes`, {
    method: "POST",
    headers: { authorization: `Bearer ${owner}`, "content-type": "application/octet-stream" },
    body: Buffer.from(JSON.stringify(themeDoc("1.0.0", { updateUrl: "https://themes.example.com/paper/index.json" }))),
  });
  assert.equal(res.status, 201, await res.text());
});
after(async () => {
  await w?.stop();
  await bare?.stop();
  await fake?.close();
  await updates?.close();
  await new Promise((done) => (publisher?.closeAllConnections(), publisher ? publisher.close(done) : done()));
});

/** The job's failure rows in the system log. */
const rows = (world, subject) => world.query(`SELECT error_code, request_id, detail FROM system_log WHERE kind = 'job.run' AND detail LIKE '${subject}%'`);

/** Runs the cron at `time` and waits for its last line; the log is complete when this returns. */
async function run(world, count, time) {
  await cron(world, time);
  return subrequests(world, count);
}

/** Runs normal crons until the pre-render is done: until then it takes every call the daily run leaves. */
async function settled() {
  for (let i = 1; i <= 6 && !/job\.run pages\.prerender .*finished=true/.test(w.log()); i++) await run(w, ++runs, DAILY + 3_600_000 + i * 600_000);
  assert.match(w.log(), /job\.run pages\.prerender .*finished=true/, "the pre-render finished");
}

/** One failing run of `job` on a fresh UTC day: exactly one coded row, the rest of the run done. */
async function failing(job, { code, lapped = true, time = DAILY + ++day * DAY } = {}) {
  w.exec(`INSERT INTO system_log (at_ms, request_id, kind, detail) VALUES (${T - 120 * DAY}, 'seed-old-${day}', 'system.deploy', 'older than 90 days')`);
  const before = rows(w, job).length;
  const whole = await run(w, ++runs, time);
  const fresh = rows(w, job).slice(before);
  assert.equal(fresh.length, 1, `${job}: ${JSON.stringify(fresh)}`);
  assert.match(fresh[0].error_code ?? "", CODE, "an error code the admin has a message for");
  if (code) assert.equal(fresh[0].error_code, code);
  assert.match(fresh[0].request_id, /^job-[0-9a-f]+$/, "the id that finds the Worker log line");
  // The update check is not lapped (its calls are the JS module's): the whole run is held instead.
  if (lapped) assertWithinBudget(jobRuns(w, job), job);
  else withinBudget(whole, job);
  console.log(`${job} failing run: ${JSON.stringify(lapped ? jobRuns(w, job).at(-1) : whole)}`);
  return fresh[0];
}

test("settings.this_year: a failing write is logged; the daily run goes on; the next day it is stored", async () => {
  w.exec("CREATE TRIGGER fail_this_year BEFORE INSERT ON settings WHEN NEW.key = 'this_year' BEGIN SELECT RAISE(ABORT, 'forced'); END");
  const time = DAILY;
  w.exec(`INSERT INTO system_log (at_ms, request_id, kind, detail) VALUES (${T - 120 * DAY}, 'seed-old-0', 'system.deploy', 'older than 90 days')`);
  await run(w, ++runs, time);
  const failed = rows(w, "settings.this_year");
  assert.equal(failed.length, 1, JSON.stringify(failed));
  assert.equal(failed[0].error_code, "store.failed");
  assert.deepEqual(w.query("SELECT id FROM system_log WHERE request_id = 'seed-old-0'"), [], "the other daily jobs ran");
  assertWithinBudget(jobRuns(w, "settings.this_year"), "settings.this_year");
  console.log(`settings.this_year failing run: ${JSON.stringify(jobRuns(w, "settings.this_year").at(-1))}`);
  w.exec("DROP TRIGGER fail_this_year");
  await run(w, ++runs, DAILY + ++day * DAY);
  assert.equal(rows(w, "settings.this_year").length, 1, "success writes no row");
  assert.ok(w.query("SELECT 1 FROM settings WHERE key = 'this_year'").length > 0, "stored once the cause is fixed");
});

test("media.uploads: a failing cleanup is logged and the daily run goes on", async () => {
  await settled();
  w.exec("ALTER TABLE media_uploads RENAME TO media_uploads_off");
  try {
    await failing("media.uploads", { code: "store.failed" });
  } finally {
    w.exec("ALTER TABLE media_uploads_off RENAME TO media_uploads");
  }
});

test("media.uploads: uploads whose cleanup fails are one row for the run, with their count", async () => {
  await settled();
  const user = w.query("SELECT id FROM users LIMIT 1")[0].id;
  for (const n of [1, 2]) {
    w.exec(
      `INSERT INTO media_uploads (user_id, r2_key, r2_upload_id, mime, stored_mime, name, bytes, part_bytes, parts, day, created_at) VALUES (${user}, 'media/stale-${n}', 'none', 'application/pdf', 'application/pdf', 's${n}.pdf', 100, 100, 1, 0, ${T - 3 * DAY})`,
    );
  }
  w.exec("CREATE TRIGGER fail_upload_delete BEFORE DELETE ON media_uploads BEGIN SELECT RAISE(ABORT, 'forced'); END");
  let row;
  try {
    row = await failing("media.uploads", { code: "store.failed" });
  } finally {
    w.exec("DROP TRIGGER fail_upload_delete");
  }
  assert.match(row.detail, /failed\t2/, "the count of uploads that failed");
  assert.equal(w.query("SELECT count(*) n FROM media_uploads")[0].n, 2, "kept for the next run");
  await run(w, ++runs, DAILY + ++day * DAY);
  assert.equal(w.query("SELECT count(*) n FROM media_uploads")[0].n, 0, "the next run cleans them");
  assert.equal(rows(w, "media.uploads").length, 2, "a clean run writes no row");
});

test("update.daily_check: GitHub and the counter both down is one row for the run", async () => {
  updates.state.counter.mode = "down";
  updates.state.release = "down";
  try {
    await failing("update.daily_check", { code: "update.github_unreachable", lapped: false });
  } finally {
    updates.state.release = null;
  }
});

test("package_updates.daily: a theme index that cannot be fetched is one row for the run", async () => {
  const row = await failing("package_updates.daily", { code: "package_updates.failed" });
  assert.match(row.detail, /status_404/, "names what failed");
});

test("package_updates.daily: a failing database read is logged", async () => {
  w.exec("ALTER TABLE packages RENAME TO packages_off");
  try {
    await failing("package_updates.daily", { code: "package_updates.failed" });
  } finally {
    w.exec("ALTER TABLE packages_off RENAME TO packages");
  }
});

test("stats.rollup: an Analytics Engine that refuses is one row, and the run still publishes", async () => {
  duePosts(w, 1, "roll-ae");
  fake.status = 500;
  try {
    await run(w, ++runs, ROLL);
  } finally {
    fake.status = 0;
  }
  const failed = rows(w, "stats.rollup");
  assert.equal(failed.length, 1, JSON.stringify(failed));
  assert.equal(failed[0].error_code, "stats.job_failed");
  assert.equal(w.query("SELECT status FROM posts WHERE slug = 'roll-ae-0'")[0].status, "published", "the rest of the run ran");
  assertWithinBudget(jobRuns(w, "stats.rollup"), "stats.rollup");
  console.log(`stats.rollup failing run (AE): ${JSON.stringify(jobRuns(w, "stats.rollup").at(-1))}`);
});

test("stats.rollup: a failing database read is logged", async () => {
  duePosts(w, 1, "roll-d1");
  w.exec("ALTER TABLE stats_daily RENAME TO stats_daily_off");
  try {
    await run(w, ++runs, ROLL + 10 * MIN);
  } finally {
    w.exec("ALTER TABLE stats_daily_off RENAME TO stats_daily");
  }
  const failed = rows(w, "stats.rollup");
  assert.equal(failed.length, 2, JSON.stringify(failed));
  assert.equal(failed[1].error_code, "stats.job_failed");
  assert.equal(w.query("SELECT status FROM posts WHERE slug = 'roll-d1-0'")[0].status, "published");
  assertWithinBudget(jobRuns(w, "stats.rollup"), "stats.rollup");
});

test("stats.salt_cleanup: a Worker with no R2 bucket logs the failed cleanup", async () => {
  // A deploy without the MEDIA binding: the salts live there.
  bare = await startWorker({ unbind: ["MEDIA"] });
  bare.exec(`INSERT INTO system_log (at_ms, request_id, kind, detail) VALUES (${T - 120 * DAY}, 'seed-old-bare', 'system.deploy', 'older than 90 days')`);
  await run(bare, 1, DAILY);
  const failed = rows(bare, "stats.salt_cleanup");
  assert.equal(failed.length, 1, JSON.stringify(failed));
  assert.equal(failed[0].error_code, "stats.job_failed");
  assert.match(failed[0].error_code, CODE);
  assert.deepEqual(bare.query("SELECT id FROM system_log WHERE request_id = 'seed-old-bare'"), [], "the other daily jobs ran");
  assertWithinBudget(jobRuns(bare, "stats.salt_cleanup"), "stats.salt_cleanup");
  console.log(`stats.salt_cleanup failing run: ${JSON.stringify(jobRuns(bare, "stats.salt_cleanup").at(-1))}`);
});
