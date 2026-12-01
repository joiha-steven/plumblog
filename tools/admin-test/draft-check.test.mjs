// The frame (editor/frame.ts) must not import editor modules, so it repeats drafts.ts `isDraft`:
// both run on the same cases here, so a draft the frame draws is one the editor reads.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url).pathname;
const out = await build({
  stdin: {
    contents: `export { isDraft as editor } from "./web/admin/src/editor/drafts"; export { isDraft as frame } from "./web/admin/src/editor/frame";`,
    resolveDir: root,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  define: { MOCK: "false" },
  nodePaths: [`${root}tools/node_modules`],
});
const { editor, frame } = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const ok = { title: "T", body: "B", base: 5, version: 2, rev: 1, savedAt: 1 };
const cases = [
  ["valid", ok, true],
  ["new post: base null, no version", { ...ok, base: null, version: undefined }, true],
  ["meta object", { ...ok, meta: {} }, true],
  ["null", null, false],
  ["a string", "x", false],
  ["moved marker", { movedTo: "1:post-2", at: 1 }, false],
  ["title missing", { ...ok, title: undefined }, false],
  ["title a number", { ...ok, title: 1 }, false],
  ["body missing", { ...ok, body: undefined }, false],
  ["body null", { ...ok, body: null }, false],
  ["base missing", { ...ok, base: undefined }, false],
  ["base a string", { ...ok, base: "5" }, false],
  ["version a string", { ...ok, version: "2" }, false],
  ["rev missing", { ...ok, rev: undefined }, false],
  ["savedAt a string", { ...ok, savedAt: "1" }, false],
  ["meta null", { ...ok, meta: null }, false],
  ["meta a string", { ...ok, meta: "m" }, false],
];
for (const [name, v, want] of cases) {
  test(`isDraft, frame and editor agree: ${name}`, () => {
    assert.equal(editor(v), want, "editor");
    assert.equal(frame(v), want, "frame");
  });
}
