// The cron pre-renders and marks (crates/worker pages/prerender.rs); see also r2cron-cleanup and r2cron-budget.
import assert from "node:assert/strict";
import { test } from "node:test";

import { cron, subrequests } from "./subreq.mjs";
import { contentVersion, emptyCache, pageKeys, r2Body, r2Row, versionId } from "./r2.mjs";
import { CACHE, read, withWorker, cronUntilDone, snapshot, deleteKeys, bump, newest, storedRow, storeHome } from "./r2cron-lib.mjs";

test("after a content change the cron stores home, the 3 newest posts, the feed and the sitemap as a reader miss would, in 3 runs; a further run stores nothing", async () => {
  await withWorker({ sample: true }, async (w) => {
    bump(w);
    const id = await versionId(w);
    const key = (p) => `pages/${id}/v${contentVersion(w)}${p}`;
    const paths = ["/", ...newest(w, 3), "/feed.xml", "/sitemap.xml"];
    assert.equal(paths.length, 6);
    // What a reader miss renders and stores; then removed, so the cron must store each itself.
    const want = {};
    for (const p of paths) {
      const r = await read(w, p);
      assert.equal(r.res.status, 200, p);
      assert.equal(r.res.headers.get(CACHE), "miss", p);
      const row = await storedRow(w, key(p));
      assert.equal(r2Body(w, row), r.body, p);
      want[p] = { body: r.body, http: row.http_metadata, custom: row.custom_metadata };
    }
    deleteKeys(w, paths.map(key));
    emptyCache(w);

    // Cleanup runs first, then as many pages as the budget holds; each later run heads those
    // and stores the rest. A post costs 13 subrequests at worst (related posts, comments and
    // Turnstile reads included), so six pages take three runs (pages/prerender.rs module docs).
    const runs = await cronUntilDone(w);
    console.log(`pre-render done in ${runs} run(s)`);
    assert.equal(runs, 3);
    for (const p of paths) {
      const row = r2Row(w, key(p));
      assert.ok(row, `${p} not pre-rendered`);
      assert.equal(r2Body(w, row), want[p].body, `${p} body`);
      assert.deepEqual(JSON.parse(row.http_metadata), JSON.parse(want[p].http), `${p} content type`);
      assert.deepEqual(JSON.parse(row.custom_metadata), JSON.parse(want[p].custom), `${p} ETag and Cache-Control`);
    }
    const before = snapshot(w);
    await cron(w);
    assert.deepEqual(snapshot(w), before, "a run after the done marker puts nothing");
  });
});


test("with no published posts the cron stores home, the feed and the sitemap only", async () => {
  await withWorker({}, async (w) => {
    await cronUntilDone(w);
    const group = `pages/${await versionId(w)}/v${contentVersion(w)}`;
    const pages = pageKeys(w).filter((k) => k.startsWith(`${group}/`)).map((k) => k.slice(group.length));
    assert.deepEqual(pages, ["/", "/feed.xml", "/sitemap.xml"]);
  });
});


test("the version marker is written once: neither a later miss nor cron runs overwrite it; the cron alone writes it too", async () => {
  await withWorker({}, async (w) => {
    await storeHome(w);
    const seen = `pages/${await versionId(w)}/.seen`;
    const first = r2Row(w, seen);
    bump(w);
    await storeHome(w);
    // Each run tries the conditional put again (no per-isolate flag on the cron path).
    await cronUntilDone(w);
    bump(w);
    await cronUntilDone(w);
    const now = r2Row(w, seen);
    assert.equal(now.version, first.version, "overwritten");
    assert.equal(now.uploaded, first.uploaded);
  });
  // No reader ever served this version.
  await withWorker({}, async (w) => {
    await cronUntilDone(w);
    assert.ok(r2Row(w, `pages/${await versionId(w)}/.seen`));
  });
});
