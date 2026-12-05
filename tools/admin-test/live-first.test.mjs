// The first toast after the lazy part loads: its text is written to a live region that is already a frame old.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/" });
for (const k of ["document", "location", "history", "Node", "HTMLElement", "addEventListener", "removeEventListener", "ResizeObserver", "MutationObserver", "getComputedStyle"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });

const root = new URL("../../", import.meta.url);
const out = await build({
  entryPoints: [new URL("web/admin/src/ui.ts", root).pathname],
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const { toast, loadExtra } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const t0 = Date.now();
await loadExtra(); // makes the live region
const live = () => document.getElementById("live");
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

test("the first toast's text is written only once the live region is at least ~100 ms old", async () => {
  assert.ok(live(), "the region exists as soon as the part has loaded");
  toast("First");
  await wait(60);
  assert.equal(live().textContent, "", "not written into a region that was just inserted");
  while (!live().textContent) await wait(10);
  assert.equal(live().textContent, "First");
  assert.ok(Date.now() - t0 >= 110, "the region was already there for the best part of 120 ms");
});

test("a later toast is announced after the usual short pause", async () => {
  toast("Second");
  await wait(20);
  assert.equal(live().textContent, "");
  await wait(80);
  assert.equal(live().textContent, "Second");
});
