// Leaving a page cancels the chunks it was loading (WebKit says "Importing a module script failed"). That is
// not a failure of the admin: nothing is logged for it, and the writer sees nothing, since the page is gone.
// A failure on a page that stays is still logged. webkit-smoke counted the cancelled ones as page errors
// in about a third of loaded runs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url).pathname;
const bus = new EventTarget();
globalThis.addEventListener = (...a) => bus.addEventListener(...a);
const bundled = await build({
  entryPoints: [`${root}web/admin/src/boot.ts`],
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  define: { AREA_HASHES: JSON.stringify({ langs: ["en"], areas: { editor: "abc" } }) },
});
const boot = await import(`data:text/javascript;base64,${Buffer.from(bundled.outputFiles[0].text).toString("base64")}`);

const logged = [];
const orig = console.error;
console.error = (...a) => void logged.push(a.join(" "));
const grace = () => new Promise((r) => setTimeout(r, 400));
const cancelled = async () => {
  throw new TypeError("Importing a module script failed.");
};

test("a failed area load on a page that stays is logged and thrown", async () => {
  await assert.rejects(boot.loadAreaText("en", "editor", cancelled));
  await grace();
  assert.equal(logged.length, 1, logged.join(" | "));
});

test("an area load cut by leaving the page is thrown but not logged, even when the page hides just after", async () => {
  logged.length = 0;
  await assert.rejects(boot.loadAreaText("en", "editor", cancelled));
  bus.dispatchEvent(new Event("pagehide"));
  await grace();
  assert.deepEqual(logged, []);
  const e = new Event("pageshow");
  e.persisted = true;
  bus.dispatchEvent(e);
  await assert.rejects(boot.loadAreaText("en", "editor", cancelled));
  await grace();
  assert.equal(logged.length, 1, "back from the cache the page is alive again");
  console.error = orig;
});
