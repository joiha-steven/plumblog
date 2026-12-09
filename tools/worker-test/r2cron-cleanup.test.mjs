// The cron deletes retired groups and version ids within bounds (crates/worker pages/prerender.rs).
import assert from "node:assert/strict";
import { test } from "node:test";

import { cron } from "./subreq.mjs";
import { contentVersion, pageKeys, r2Row, seed, versionId } from "./r2.mjs";
import { withWorker, doneKey, cronUntilDone, bump, newest, storeHome } from "./r2cron-lib.mjs";

test("cleanup keeps the running id and the 5 newest marked ids; deletes an older marked id and an unmarked one", async () => {
  await withWorker({}, async (w) => {
    await storeHome(w);
    const cv = contentVersion(w);
    const now = Date.now();
    const keep = [];
    const gone = [];
    // Six marked ids, newest first: the first five are kept.
    for (let i = 1; i <= 6; i++) {
      const fake = `fake-${i}`;
      const keys = [`pages/${fake}/.seen`, `pages/${fake}/v${cv}/`, `pages/${fake}/v${cv}/a`];
      seed(w, keys, now - i * 3_600_000);
      (i <= 5 ? keep : gone).push(...keys);
    }
    // No marker: counts as oldest, so it goes although it is newer than all of them.
    const unmarked = [`pages/unmarked/v${cv}/`, `pages/unmarked/v${cv}/b`];
    seed(w, unmarked);
    gone.push(...unmarked);
    const id = await versionId(w);
    const current = pageKeys(w).filter((k) => k.startsWith(`pages/${id}/`));

    await cronUntilDone(w);
    const after = pageKeys(w);
    console.log("after cleanup:", after.join(", "));
    for (const k of [...keep, ...current]) assert.ok(after.includes(k), `${k} was deleted`);
    for (const k of gone) assert.ok(!after.includes(k), `${k} was kept`);
    assert.ok(!after.some((k) => !k.startsWith(`pages/${id}/`) && !keep.includes(k)), "nothing else kept");
  });
});


test("dead content versions go by group: v1 goes, v10 and v11 stay (v1 is a prefix of both)", async () => {
  await withWorker({}, async (w) => {
    w.exec("UPDATE site SET content_version = 10 WHERE id = 1");
    await storeHome(w);
    const id = await versionId(w);
    const dead = [`pages/${id}/v1/`, `pages/${id}/v1/a`, `pages/${id}/v1-t0123456789abcdef/a`, `pages/${id}/.done-v1`];
    const live = [`pages/${id}/v10/x`, `pages/${id}/v11/x`];
    seed(w, [...dead, ...live]);
    await cronUntilDone(w);
    const after = pageKeys(w);
    console.log("after cleanup:", after.join(", "));
    for (const k of dead) assert.ok(!after.includes(k), `${k} was kept`);
    for (const k of live) assert.ok(after.includes(k), `${k} was deleted`);
  });
});


test("one run deletes at most the bound (10 here) of the running id's dead groups; the next runs continue, then it is done", async () => {
  await withWorker({ vars: { PLUMBLOG_TEST_PAGE_DELETES: "10" } }, async (w) => {
    await storeHome(w);
    const id = await versionId(w);
    const cv = contentVersion(w);
    const group = `pages/${id}/v${cv}/`;
    seed(w, Array.from({ length: 25 }, (_, i) => `${group}bulk-${String(i).padStart(2, "0")}`));
    // 26 dead keys: the 25 and the old home.
    bump(w);
    const deleted = [];
    for (let i = 0; i < 3; i++) {
      const before = pageKeys(w);
      await cron(w);
      const after = new Set(pageKeys(w));
      const gone = before.filter((k) => !after.has(k));
      assert.ok(gone.every((k) => k.startsWith(group)), gone.join(", "));
      deleted.push(gone.length);
      assert.equal(Boolean(r2Row(w, await doneKey(w))), i === 2, `done marker after run ${i + 1}`);
    }
    assert.deepEqual(deleted, [10, 10, 6]);
    assert.ok(!pageKeys(w).some((k) => k.startsWith(group)));
  });
});


test("an id whose listing is cut before its marker is not ranked, so not deleted as unmarked", async () => {
  await withWorker({}, async (w) => {
    await storeHome(w);
    const cv = contentVersion(w);
    // 1,001 live done markers sort before `.seen`: the id's one list call (1,000 keys) ends
    // before the marker.
    const many = Array.from({ length: 1001 }, (_, i) => `pages/many/.done-v${cv}-t${String(i).padStart(16, "0")}`);
    seed(w, [...many, `pages/many/.seen`, `pages/many/v${cv}/`]);
    for (let i = 0; i < 2; i++) await cron(w);
    const after = new Set(pageKeys(w));
    assert.ok(after.has("pages/many/.seen"), "marker deleted");
    assert.ok(after.has(`pages/many/v${cv}/`), "page deleted");
    assert.equal([...after].filter((k) => k.startsWith("pages/many/")).length, 1003);
  });
});
