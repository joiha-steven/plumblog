// The editor's theme type (web/admin/src/early.ts): a stylesheet link started at the route, one
// per open with a URL of its own, the last theme's link kept until the new one is in, and never
// a failure for the editor: it keeps the admin's own type.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url).pathname;
const out = await build({ entryPoints: [`${root}web/admin/src/early.ts`], bundle: true, write: false, format: "esm" });
// A page that loads nothing by itself: the test says when a link's answer comes.
const head = [];
const fake = {
  head: { append: (l) => head.push(l) },
  createElement: () => ({
    attrs: {},
    setAttribute(k, v) { this.attrs[k] = v; },
    remove() { head.splice(head.indexOf(this), 1); },
  }),
  querySelector: () => head.find((l) => "data-editor-type" in l.attrs) ?? null,
};
Object.defineProperty(globalThis, "document", { value: fake, configurable: true, writable: true });
const { editorTypeReady, startEditorType } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const links = () => [...head];
const settle = (link, event) => link[event]();
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

test("a link per open, the old one kept until the new one is in", async () => {
  startEditorType();
  assert.equal(links().length, 1);
  assert.match(links()[0].href, /^\/admin\/editor-type\.css\?\d+$/);
  const ready = editorTypeReady();
  settle(links()[0], "onload");
  await ready;
  // A second start within a moment is the same start (boot and route).
  startEditorType();
  assert.equal(links().length, 1);
  await pause(2100);
  // A theme switch: the next open adds its own link, and the first goes when it has loaded.
  startEditorType();
  assert.equal(links().length, 2);
  assert.notEqual(links()[0].href, links()[1].href);
  const next = editorTypeReady();
  settle(links()[1], "onload");
  await next;
  assert.equal(links().length, 1);
});

test("a failed load leaves the last sheet and does not hold the editor back", async () => {
  await pause(2100);
  const before = links()[0];
  startEditorType();
  const ready = editorTypeReady();
  settle(links()[1], "onerror");
  await ready;
  assert.deepEqual(links(), [before]);
});

test("a slow answer holds the editor back for 3 s at most", async () => {
  await pause(2100);
  startEditorType();
  const t0 = Date.now();
  await editorTypeReady();
  assert.ok(Date.now() - t0 >= 2800 && Date.now() - t0 < 4000);
});
