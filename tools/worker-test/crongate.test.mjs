// The JS cron gate (crates/worker/js/entry.mjs, `due`): a cron run loads wasm only when a job
// has work, since a cold wasm start costs ~50 ms CPU on every */10 run (issue #124).
// How "loaded" is observed: test builds' index.js sets a global when evaluated
// (`scripts/worker-entry --mark-loaded`) and /healthz, which the entry answers without wasm,
// reports it as `x-plumblog-wasm: loaded`. The global sticks for the isolate, so each check
// starts a new isolate on the same D1 and R2 (`fresh`). A restart is a new version id, so the
// done marker is renamed to it, standing in for a new isolate of one version (as entry.test.mjs
// moves Cache API entries).
import assert from "node:assert/strict";
import { after, before, describe, test } from "node:test";

import { seedSample, startWorker } from "./harness.mjs";
import { contentVersion, r2Row, renameR2, versionId } from "./r2.mjs";
import { DAILY, NORMAL, createHook, cron, duePosts, gate, gateRuns, jobRuns, receiver } from "./subreq.mjs";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
/** The pre-render's done marker: the version, then `-y` while a stored this_year is live (pages::year). */
const doneKey = (id, w) => {
  const y = Number.parseInt(w.query("SELECT value_json v FROM settings WHERE key = 'this_year'")[0]?.v, 10);
  return `pages/${id}/.done-v${contentVersion(w)}${Number.isSafeInteger(y) && Date.now() < Date.UTC(y, 11, 29, 12) ? "-y" : ""}`;
};

async function wasmLoaded(w) {
  const res = await fetch(`${w.url}/healthz`);
  await res.text();
  return res.headers.get("x-plumblog-wasm") === "loaded";
}

/** Fires one run and returns its gate line. */
async function fire(w, time = NORMAL) {
  const n = gateRuns(w).length + 1;
  await cron(w, time);
  return gate(w, n);
}

/** Runs the cron until this version's pages are marked done. */
async function untilDone(w) {
  const done = doneKey(await versionId(w), w);
  for (let i = 0; i < 4; i++) {
    if (r2Row(w, done)) return;
    await cron(w);
  }
  assert.ok(r2Row(w, done), `${done} not written`);
}

describe("cron gate", () => {
  let w;
  let recv;
  let hook;

  /** A new isolate with nothing loaded; the finished version's done marker moves with it. */
  async function fresh(vars = {}) {
    const old = await versionId(w);
    await w.stop({ keepState: true });
    w = await startWorker({ state: w.state, vars });
    const done = doneKey(old, w);
    if (r2Row(w, done)) renameR2(w, done, doneKey(await versionId(w), w));
    assert.equal(await wasmLoaded(w), false, "a fresh isolate starts without wasm");
  }

  before(async () => {
    recv = await receiver();
    w = await startWorker();
    await seedSample(w);
    hook = await createHook(w, recv);
    await untilDone(w);
  });
  after(async () => {
    await w?.stop();
    await recv?.close();
  });

  test("an idle run (nothing due) never loads the wasm", async () => {
    await fresh();
    await cron(w);
    assert.equal(await wasmLoaded(w), false, "the idle run loaded wasm");
    const g = await gate(w, 1);
    assert.deepEqual(g, { idle: true, why: "", calls: 2 }, "one D1 query and one R2 head");
    assert.doesNotMatch(w.log(), /job\.run/);
  });

  test("a due scheduled post loads the wasm and is published", async () => {
    duePosts(w, 1, "gate-due");
    const g = await fire(w);
    assert.equal(g.why, "posts");
    assert.equal(g.calls, 1, "due after the D1 query: no R2 head");
    assert.equal(await wasmLoaded(w), true);
    assert.equal(w.query("SELECT status FROM posts WHERE slug = 'gate-due-0'")[0].status, "published");
    // Publishing changed content: the next runs pre-render it, then the gate is idle again.
    await untilDone(w);
  });

  test("a due webhook delivery loads the wasm and is sent", async () => {
    await fresh();
    const now = Date.now();
    w.exec(`INSERT INTO webhook_deliveries (webhook_id, msg_id, event, payload, next_at_ms, created_at_ms) VALUES (${hook}, 'msg_gate', 'post.published', '{}', ${now}, ${now})`);
    const g = await fire(w);
    assert.equal(g.why, "deliveries");
    assert.equal(await wasmLoaded(w), true);
    const row = w.query("SELECT attempts, last_status FROM webhook_deliveries WHERE msg_id = 'msg_gate'")[0];
    assert.deepEqual({ ...row }, { attempts: 1, last_status: 200 });
  });

  test("a content change loads the wasm; once its pages are done, the next run is idle", async () => {
    await fresh();
    w.exec("UPDATE site SET content_version = content_version + 1 WHERE id = 1");
    const g = await fire(w);
    assert.equal(g.why, "pages");
    assert.equal(g.calls, 2);
    assert.equal(await wasmLoaded(w), true);
    await untilDone(w);
    await fresh();
    assert.equal((await fire(w)).idle, true);
    assert.equal(await wasmLoaded(w), false, "the run after done loaded wasm");
  });

  test("the daily slot always loads the wasm, with no gate calls", async () => {
    await fresh();
    assert.deepEqual(await fire(w, DAILY), { idle: false, why: "daily", calls: 0 });
    assert.equal(await wasmLoaded(w), true);
    // A site's first daily run stores `this_year`, a new content version
    // (docs/decisions/2026-12-09-date-style.md): its pages finish before the next test.
    await untilDone(w);
  });

  test("the stats rollup window loads the wasm once the read token is set, after the gate's one query; the wasm checks the days", async () => {
    // A non-hex account id: the wasm's rollup refuses it before any fetch (stats::client), so
    // this file never calls the real SQL API.
    const stats = { STATS_ACCOUNT_ID: "not-an-account", STATS_READ_TOKEN: "t", PLUMBLOG_SITE_ID: "dev" };
    const window = DAILY - 170 * 60_000; // 00:22, the window's first run
    const later = DAILY - 100 * 60_000; // 01:32, past the window
    await fresh(stats);
    assert.deepEqual(await fire(w, later), { idle: true, why: "", calls: 2 }, "past the window");
    // One D1 query (no R2 head): it tells the wasm no comment notice is due.
    assert.deepEqual(await fire(w, window), { idle: false, why: "stats", calls: 1 }, "due, after the one query");
    assert.equal(await wasmLoaded(w), true);
    assert.equal(jobRuns(w, "comments.notify").length, 0, "no comment.pending subscriber: the notice job is skipped, no read");
    assert.match(w.log(), /stats\.rollup skipped: STATS_ACCOUNT_ID missing or malformed/);
    await fresh({ ...stats, STATS_READ_TOKEN: "" });
    assert.equal((await fire(w, window)).idle, true, "no read token: the window is not a reason");
    // The one token alone (an updater-only blog, issue #908): stats is not connected.
    await fresh({ CLOUDFLARE_TOKEN: "t", PLUMBLOG_SITE_ID: "dev" });
    assert.equal((await fire(w, window)).idle, true, "a CLOUDFLARE_TOKEN without STATS_ACCOUNT_ID opens nothing");
  });

  test("a D1 failure in the gate loads the wasm and is logged", async () => {
    await fresh();
    w.exec("ALTER TABLE site RENAME TO site_gone");
    let g;
    try {
      g = await fire(w);
    } finally {
      w.exec("ALTER TABLE site_gone RENAME TO site");
    }
    assert.equal(g.why, "error");
    assert.equal(await wasmLoaded(w), true);
    for (let i = 0; i < 50 && !/cron\.gate failed, wasm runs the jobs: .*site/.test(w.log()); i++) await sleep(100);
    assert.match(w.log(), /cron\.gate failed, wasm runs the jobs: .*site/);
  });

  test("a missing page bucket (an R2 failure) loads the wasm and is logged", async () => {
    await fresh({ PLUMBLOG_TEST_PAGE_BUCKET: "NO_SUCH_BUCKET" });
    const g = await fire(w);
    assert.equal(g.why, "error");
    assert.equal(await wasmLoaded(w), true);
    assert.match(w.log(), /cron\.gate failed, wasm runs the jobs/);
  });
});
