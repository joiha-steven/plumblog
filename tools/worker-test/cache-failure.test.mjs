// A render that cannot happen answers 500 with `Cache-Control: no-store`, so no cache keeps it
// (docs/ARCHITECTURE.md, Cache engine). Here the content version cannot be read: the site row is gone.
import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { seedSample, startWorker } from "./harness.mjs";

let worker;
before(async () => {
  worker = await startWorker();
  await seedSample(worker);
});
after(async () => {
  await worker?.stop();
});

test("a failed render is a 500 with no-store, and is not kept", async () => {
  worker.exec("DELETE FROM site WHERE id = 1");
  for (const path of ["/", "/reading-on-screens"]) {
    const res = await fetch(`${worker.url}${path}`);
    await res.text();
    assert.equal(res.status, 500, path);
    assert.equal(res.headers.get("cache-control"), "no-store", path);
    assert.notEqual(res.headers.get("x-plumblog-cache"), "hit", path);
  }
});
