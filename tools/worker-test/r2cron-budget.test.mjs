// The cron under R2 failures and subrequest budgets (crates/worker pages/prerender.rs).
import assert from "node:assert/strict";
import { test } from "node:test";

import { DAILY, assertWithinBudget, cron, duePosts, gate, jobRuns, receiver, subrequests } from "./subreq.mjs";
import { contentVersion, pageKeys, seed, versionId } from "./r2.mjs";
import { CACHE, sleep, read, withWorker, cronUntilDone, snapshot, bump, newest, storeHome } from "./r2cron-lib.mjs";

test("an R2 failure during the cron logs pages.prerender_failed; the publish job still publishes", async () => {
  await withWorker({ sample: true, vars: { PLUMBLOG_TEST_PAGE_BUCKET: "NO_SUCH_BUCKET" } }, async (w) => {
    duePosts(w, 1, "r2cron-due");
    await cron(w);
    assert.equal(w.query("SELECT status FROM posts WHERE slug = 'r2cron-due-0'")[0].status, "published");
    const jobs = w.query("SELECT error_code, detail FROM system_log WHERE kind = 'job.run' ORDER BY id");
    console.log("job.run:", JSON.stringify(jobs));
    assert.ok(jobs.some((j) => j.error_code === null && j.detail.startsWith("posts.publish_due\npublished\t1")));
    const failed = jobs.filter((j) => j.error_code === "pages.prerender_failed");
    assert.equal(failed.length, 1);
    assert.match(failed[0].detail, /^pages\.prerender\n/);
    for (let i = 0; i < 50 && !/pages\.prerender_failed job=pages\.prerender/.test(w.log()); i++) await sleep(100);
    assert.match(w.log(), /pages\.prerender_failed job=pages\.prerender failed=bucket/);
  });
});


test("a post rendered without its comments (not cacheable) is never stored, is marked handled, and does not hold back the done marker", async () => {
  await withWorker({ sample: true }, async (w) => {
    w.exec(
      "INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'true', 0); " +
        "UPDATE posts SET comments_enabled = 1; ALTER TABLE comments RENAME TO comments_gone",
    );
    bump(w);
    const posts = newest(w, 3);
    const r = await read(w, posts[0]);
    assert.equal(r.res.status, 200);
    assert.equal(r.res.headers.get(CACHE), "bypass", "the reader gets it uncached");
    const runs = await cronUntilDone(w);
    console.log(`done in ${runs} run(s)`);
    const id = await versionId(w);
    const group = `pages/${id}/v${contentVersion(w)}`;
    const pages = pageKeys(w).filter((k) => k.startsWith(`${group}/`)).map((k) => k.slice(group.length));
    assert.deepEqual(pages, ["/", "/feed.xml", "/sitemap.xml"], "shared pages stored, posts not");
    const skip = `pages/${id}/.skip-v${contentVersion(w)}`;
    const handled = pageKeys(w).filter((k) => k.startsWith(`${skip}/`)).map((k) => k.slice(skip.length));
    assert.deepEqual(handled.sort(), [...posts].sort(), "each post marked handled");
    // A further run renders nothing: no new comment read, no put (the gate keeps it idle).
    // The log is wrangler's stdout, read as it streams in: the done runs' lines can land after
    // the marker does. Wait for all of them (the reader's render, then one per post) before
    // counting, or a late line looks like a render of the run below.
    const failedReads = () => (w.log().match(/comments\.read_failed/g) ?? []).length;
    const expected = 1 + posts.length;
    for (let i = 0; i < 100 && failedReads() < expected; i++) await sleep(50);
    const reads = failedReads();
    assert.equal(reads, expected, "one failed comment read per render so far (reader + each post)");
    // The gate's one query names the comments table (the notice check), so it is given back for
    // that run; the wasm would only fail to read it again, which is what this run must not do.
    w.exec("ALTER TABLE comments_gone RENAME TO comments");
    const before = snapshot(w);
    await cron(w);
    assert.equal((await gate(w, runs + 1)).idle, true, "the run after done is idle");
    assert.deepEqual(snapshot(w), before);
    w.exec("ALTER TABLE comments RENAME TO comments_gone");
    // A reader still gets the post, rendered.
    const again = await read(w, posts[1]);
    assert.equal(again.res.status, 200);
    assert.equal(again.res.headers.get(CACHE), "bypass");
    // That render logs one line after anything the run above logged (one ordered stdout), so
    // once it shows, every line the run printed is in: exactly one more means the run rendered
    // nothing.
    for (let i = 0; i < 100 && failedReads() < reads + 1; i++) await sleep(50);
    assert.equal(failedReads(), reads + 1, "a post was rendered again");
  });
});


test("worst-case runs make no more subrequests than they budget, and budget at most 50", async () => {
  const recv = await receiver();
  try {
    await withWorker({ sample: true }, async (w) => {
      // The costliest post pages: tagged posts (the related-posts read), comments open and a
      // Turnstile key with an origin (the key's two reads), so every optional read happens.
      w.exec("INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'true', 0), ('origin', '\"https://blog.test\"', 0), ('turnstile_site_key', '\"1x00000000000000000000AA\"', 0); UPDATE posts SET comments_enabled = 1");
      assert.ok(Number(w.query("SELECT count(*) AS n FROM post_tags")[0].n) > 0, "the sample posts have tags");
      const hook = await fetch(`${w.url}/__webhooks/create?${new URLSearchParams({ url: recv.url, events: "post.published" })}`, { method: "POST" });
      assert.equal(hook.status, 200, await hook.text());
      await storeHome(w);
      const id = await versionId(w);
      const cv = contentVersion(w);
      // Eight old marked ids (more lists, three to delete) and dead groups under the running id.
      for (let i = 1; i <= 8; i++) seed(w, [`pages/old-${i}/.seen`, `pages/old-${i}/v${cv}/`], Date.now() - i * 3_600_000);
      seed(w, Array.from({ length: 40 }, (_, i) => `pages/${id}/v${cv}/junk-${i}`));
      bump(w);
      // Due webhook deliveries and posts to publish, on the daily run (its prunes too).
      const now = Date.now();
      const webhookId = w.query("SELECT id FROM webhooks")[0].id;
      for (let i = 0; i < 4; i++) {
        w.exec(`INSERT INTO webhook_deliveries (webhook_id, msg_id, event, payload, next_at_ms, created_at_ms) VALUES (${webhookId}, 'msg_${i}', 'post.published', '{}', ${now}, ${now})`);
      }
      duePosts(w, 2, "budget-due");
      const runs = [];
      await cron(w, DAILY);
      runs.push(await subrequests(w, 1));
      await cron(w);
      runs.push(await subrequests(w, 2));
      console.log("subrequests per run:", JSON.stringify(runs));
      for (const [i, r] of runs.entries()) {
        assert.ok(r.counted <= r.budgeted, `run ${i + 1}: counted ${r.counted} > budgeted ${r.budgeted}`);
        assert.ok(r.budgeted <= 50, `run ${i + 1}: budgeted ${r.budgeted}`);
      }
      assert.ok(runs[0].counted > 30, `the first run is heavy: ${runs[0].counted}`);
      assert.equal(assertWithinBudget(jobRuns(w, "pages.prerender"), "pages.prerender").length, 2);
    });
  } finally {
    await recv.close();
  }
});

const published = (w, name) => Number(w.query(`SELECT count(*) AS n FROM posts WHERE slug LIKE '${name}-%' AND status = 'published'`)[0].n);


test("more due posts than the cap: the cap (14) is published, the rest next run; calls do not grow with the posts (measured)", async () => {
  // webhooks::PUBLISH_PER_RUN and PUBLISH_FIXED: the due read, the webhook list, the URL
  // settings, one batch (publish and queue) and the job.run entry, however many posts.
  const CAP = 14;
  const PUBLISH_FIXED = 5;
  const recv = await receiver();
  try {
    await withWorker({ sample: true }, async (w) => {
      const hook = await fetch(`${w.url}/__webhooks/create?${new URLSearchParams({ url: recv.url, events: "post.published" })}`, { method: "POST" });
      assert.equal(hook.status, 200, await hook.text());
      duePosts(w, CAP + 2, "budget-many");
      await cron(w);
      const run1 = await subrequests(w, 1);
      assert.equal(published(w, "budget-many"), CAP);
      await cron(w);
      const run2 = await subrequests(w, 2);
      assert.equal(published(w, "budget-many"), CAP + 2);
      const pub = assertWithinBudget(jobRuns(w, "posts.publish_due"), "posts.publish_due");
      console.log("runs:", JSON.stringify([run1, run2]), "publish job:", JSON.stringify(pub));
      for (const r of [run1, run2]) {
        assert.ok(r.counted <= r.budgeted, `counted ${r.counted} > budgeted ${r.budgeted}`);
        assert.ok(r.budgeted <= 50, `budgeted ${r.budgeted}`);
      }
      assert.equal(pub.length, 2);
      // 14 posts and 2 posts cost the same calls: nothing is read or written per post.
      assert.deepEqual(pub.map((p) => p.counted), [PUBLISH_FIXED, PUBLISH_FIXED], "calls per run, not per post");
      for (const p of pub) assert.equal(p.counted, p.budgeted, "the publish job counts exactly what it calls");
    });
  } finally {
    await recv.close();
  }
});
