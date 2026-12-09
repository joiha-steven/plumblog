// The editor's theme type (web/admin/src/editor/type.ts): a stylesheet link started at the route, one
// per open with a URL of its own, the last theme's link kept until the new one is in, and never
// a failure for the editor: it keeps the admin's own type.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url).pathname;
const out = await build({ entryPoints: [`${root}web/admin/src/editor/type.ts`], bundle: true, write: false, format: "esm" });
// A page that loads nothing by itself: the test says when a link's answer comes.
const head = [];
const fake = {
  head: { append: (l) => head.push(l) },
  createElement: () => ({
    attrs: {},
    setAttribute(k, v) { this.attrs[k] = v; },
    remove() { if (head.includes(this)) head.splice(head.indexOf(this), 1); },
  }),
  querySelectorAll: () => head.filter((l) => "data-editor-type" in l.attrs),
  querySelector: () => head.find((l) => "data-editor-type" in l.attrs) ?? null,
};
Object.defineProperty(globalThis, "document", { value: fake, configurable: true, writable: true });
const { editorTypeReady, startEditorType } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const links = () => [...head];
const settle = (link, event) => link[event]();
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

test("a link per open, the old one kept until the new one is in; the boot's start and the route's are one", async () => {
  startEditorType(true);
  assert.equal(links().length, 1);
  assert.match(links()[0].href, /^\/admin\/editor-type\.css\?\d+-\d+$/);
  startEditorType(); // the route of the same open
  assert.equal(links().length, 1);
  const ready = editorTypeReady();
  settle(links()[0], "onload");
  await ready;
  // A theme switch: the next open adds its own link, and the first goes when it has loaded.
  startEditorType();
  assert.equal(links().length, 2);
  assert.notEqual(links()[0].href, links()[1].href);
  const next = editorTypeReady();
  settle(links()[1], "onload");
  await next;
  assert.equal(links().length, 1);
});

test("a failed load leaves the last sheet, says so, and does not hold the editor back", async () => {
  const before = links()[0];
  const errors = [];
  const log = console.error;
  console.error = (...a) => errors.push(a.join(" "));
  startEditorType();
  const ready = editorTypeReady();
  settle(links()[1], "onerror");
  await ready;
  console.error = log;
  assert.deepEqual(links(), [before]);
  assert.equal(errors.length, 1);
  assert.match(errors[0], /did not load.*failed/);
});

test("no answer in 3 s: the editor goes on and the late sheet is not let in", async () => {
  const errors = [];
  const log = console.error;
  console.error = (...a) => errors.push(a.join(" "));
  startEditorType();
  const t0 = Date.now();
  const late = links()[1];
  await editorTypeReady();
  console.error = log;
  assert.ok(Date.now() - t0 >= 2800 && Date.now() - t0 < 4000);
  assert.equal(links().includes(late), false, "taken away, so a late answer cannot move the text");
  assert.match(errors[0], /no answer in 3 s/);
});

test("a slow older link cannot win over a newer one, and links do not pile up", async () => {
  startEditorType();
  const first = links().at(-1);
  startEditorType();
  const second = links().at(-1);
  assert.notEqual(first, second);
  const ready = editorTypeReady();
  settle(second, "onload");
  await ready;
  assert.deepEqual(links(), [second], "the newest one is in and took the others away");
  settle(first, "onload"); // the older answer comes last
  assert.deepEqual(links(), [second], "and it is not let in");
});
