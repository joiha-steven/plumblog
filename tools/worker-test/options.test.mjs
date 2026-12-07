// Theme options through the real Worker and local D1: a stored value reaches the rendered
// page (the content version bumps, so the cached copy is replaced), and a value that does not
// fit its declaration falls back to the default without breaking the page.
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

const get = (path) => fetch(`${worker.url}${path}`);
const put = async (key, json) => {
  const res = await fetch(`${worker.url}/__option?owner=theme&id=spring&key=${key}`, { method: "POST", body: json });
  assert.equal(res.status, 200, await res.text());
};
const excerpts = (html) => (html.match(/<p class="excerpt">/g) ?? []).length;

test("an option change reaches the cached page", async () => {
  const first = await get("/");
  const before = await first.text();
  assert.equal((await get("/")).headers.get("x-plumblog-cache"), "hit", "cached before the change");
  assert.match(before, /--c-accent:light-dark\(#8a2d6f,#d898c8\)/);

  await put("accent", '{"light":"#123456","dark":"#abcdef"}');
  await put("excerpt_words", "0");

  const res = await get("/");
  assert.equal(res.headers.get("x-plumblog-cache"), "miss", "new content version, new key");
  assert.notEqual(res.headers.get("etag"), first.headers.get("etag"));
  const html = await res.text();
  assert.match(html, /--c-accent:light-dark\(#123456,#abcdef\)/);
  assert.ok(excerpts(html) < excerpts(before), `${excerpts(before)} -> ${excerpts(html)}`);
});

test("a stored value that does not fit falls back to the default", async () => {
  await put("accent", '{"light":"red}body{display:none","dark":"#000"}');
  await put("excerpt_words", '"lots"');
  const res = await get("/");
  assert.equal(res.status, 200);
  const html = await res.text();
  assert.match(html, /--c-accent:light-dark\(#8a2d6f,#d898c8\)/);
  assert.ok(!html.includes("red}body{display:none"), "the injected value never reaches the CSS");
});

test("the bundled stats plugin: off by default, then enabled with its option, it puts the beacon on reader pages", async () => {
  const beacon = "<script>(function(R){";
  const off = await (await get("/")).text();
  assert.ok(!off.includes(beacon) && !off.includes("/_pb/hit"), "disabled: not a byte of it");

  // Enabled with a stored option (off; respect_dnt defaults to on), read back by the one
  // render-options statement.
  worker.exec("INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', 1, 1)");
  const res = await fetch(`${worker.url}/__option?owner=plugin&id=stats&key=respect_dnt`, { method: "POST", body: "false" });
  assert.equal(res.status, 200, await res.text());
  for (const path of ["/", "/reading-on-screens"]) {
    const html = await (await get(path)).text();
    assert.equal(html.split(beacon).length - 1, 1, `${path}: the script appears once`);
    assert.ok(html.includes("})(0)</script>"), `${path}: respect_dnt reaches the script`);
  }

  // Disabled again: gone.
  worker.exec("UPDATE plugins SET enabled = 0 WHERE id = 'stats'");
  await fetch(`${worker.url}/__option?owner=plugin&id=stats&key=respect_dnt`, { method: "POST", body: "true" });
  assert.ok(!(await (await get("/")).text()).includes(beacon), "disabled: gone");
});
