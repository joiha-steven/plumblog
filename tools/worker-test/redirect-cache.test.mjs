// Shape redirects (a trailing slash, /tag/<any>/page/1) are kept in the Cache API only when their
// target exists: a random URL of those shapes must not add one entry each (#269).
import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";

import { seedSample, startWorker } from "./harness.mjs";
import { cacheKeys } from "./r2.mjs";

let worker;
before(async () => {
  worker = await startWorker();
  await seedSample(worker);
});
after(async () => {
  await worker?.stop();
});

const get = async (path) => {
  const res = await fetch(`${worker.url}${path}`, { redirect: "manual" });
  await res.text();
  return res;
};
const target = (res) => new URL(res.headers.get("location"), worker.url).pathname;

test("shape redirects to missing targets leave the cache unchanged, and still redirect", async () => {
  // A real page is cached as before: the baseline holds at least its entry.
  await get("/reading-on-screens");
  await sleep(1000);
  const before = cacheKeys(worker).length;
  assert.ok(before >= 1, "a real page is cached");

  const cases = [];
  for (let n = 0; n < 8; n++) {
    cases.push([`/random-${n}/`, `/random-${n}`]);
    cases.push([`/tag/anything-${n}/page/1`, `/tag/anything-${n}`]);
    cases.push([`/series/anything-${n}/page/1`, `/series/anything-${n}`]);
    cases.push([`/en/random-${n}`, `/random-${n}`]);
  }
  for (const [from, to] of cases) {
    const res = await get(from);
    assert.equal(res.status, 301, from);
    assert.equal(target(res), to, from);
    assert.equal(res.headers.get("x-plumblog-cache"), "bypass", `${from}: its target is a 404, nothing is kept`);
  }
  await sleep(1500); // the cache write, if any, runs after the response
  assert.equal(cacheKeys(worker).length, before, "redirects added Cache API entries");

  // Repeats of a missing target are never served from the cache either.
  const again = await get("/random-0/");
  assert.equal(again.status, 301);
  assert.notEqual(again.headers.get("x-plumblog-cache"), "hit");
});

test("shape redirects to a real target are kept and hit the cache", async () => {
  for (const [from, to] of [
    ["/reading-on-screens/", "/reading-on-screens"],
    ["/page/1", "/"],
    ["/en/reading-on-screens", "/reading-on-screens"],
  ]) {
    const miss = await get(from);
    assert.equal(miss.status, 301, from);
    assert.equal(target(miss), to, from);
    assert.equal(miss.headers.get("x-plumblog-cache"), "miss", from);
    let hit;
    for (let i = 0; i < 20 && !hit; i++) {
      const res = await get(from);
      if (res.headers.get("x-plumblog-cache") === "hit") hit = res;
      else await sleep(100);
    }
    assert.ok(hit, `${from} never came from the cache`);
    assert.equal(hit.status, 301);
    assert.equal(target(hit), to);
  }
});
