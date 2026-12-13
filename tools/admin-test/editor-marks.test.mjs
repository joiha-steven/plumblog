// The ring mark in the editor (`@@text@@`, `@@{red}text@@`): the toggle command, the menu entries,
// the live decoration's pairing (a mirror of crates/markdown/src/marks.rs) and the word count.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";
import { countText } from "../../web/admin/src/editor/words.ts";
import { countText as frameCount } from "../../web/admin/src/editor/frame-count.ts";

const root = new URL("../../", import.meta.url);
const src = (p) => JSON.stringify(new URL(`web/admin/src/${p}`, root).pathname);
const out = await build({
  stdin: {
    contents: `export * from ${src("editor/commands.ts")};
      export { BLOCKS } from ${src("editor/blocks.ts")};
      export { INLINE_MARK } from ${src("editor/cm.ts")};
      export { EditorState, EditorSelection } from "@codemirror/state";`,
    resolveDir: new URL("web/admin/src/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

/** A stand-in view over a state: `dispatch` applies the spec, `focus` has nothing to focus. */
function view(doc, from, to) {
  const v = { state: m.EditorState.create({ doc, selection: m.EditorSelection.range(from, to) }), dispatch: (s) => (v.state = v.state.update(s).state), focus() {} };
  return v;
}
const text = (v) => v.state.doc.toString();
const sel = (v) => v.state.sliceDoc(v.state.selection.main.from, v.state.selection.main.to);

test("ring wraps the selection, the same ink again unwraps it, the other ink changes the tag", () => {
  const v = view("a word b", 2, 6);
  m.ring(v, "ink");
  assert.equal(text(v), "a @@word@@ b");
  assert.equal(sel(v), "word");
  assert.equal(m.ringAt(v), "ink");
  m.ring(v, "red");
  assert.equal(text(v), "a @@{red}word@@ b");
  assert.equal(sel(v), "word");
  assert.equal(m.ringAt(v), "red");
  m.ring(v, "red");
  assert.equal(text(v), "a word b");
  assert.equal(sel(v), "word");
  assert.equal(m.ringAt(v), undefined);
});

test("ring and highlight do not read each other's marks", () => {
  const v = view("==x==", 2, 3);
  assert.equal(m.ringAt(v), undefined);
  m.ring(v, "ink");
  assert.equal(text(v), "==@@x@@==");
  assert.equal(m.highlightAt(view("@@x@@", 2, 3)), undefined);
});

test("the slash menu offers the ring, plain and red, as inline marks", () => {
  for (const [id, open] of [["ring", "@@"], ["ring_red", "@@{red}"]]) {
    const b = m.BLOCKS.find((x) => x.id === id);
    assert.ok(b, `no block ${id}`);
    const v = view("a /ring", 2, 7); // the slash query is replaced by an empty pair, the caret inside
    b.run(v, 2, 7);
    assert.equal(text(v), `a ${open}@@`);
    assert.equal(v.state.selection.main.head, 2 + open.length);
  }
});

const found = (line) => [...line.matchAll(m.INLINE_MARK)].map((x) => x[0]);

test("the live ring pairs like the renderer: words at the edge, not inside a word or an address", () => {
  assert.deepEqual(found("a @@b@@ c"), ["@@b@@"]);
  assert.deepEqual(found("a @@{red}b c@@ d"), ["@@{red}b c@@"]);
  assert.deepEqual(found("a@@b"), []);
  assert.deepEqual(found("mail a@@b.com now"), []);
  assert.deepEqual(found("a @@ b @@ c"), []);
  assert.deepEqual(found("@@@x@@@"), []);
});

test("ring marks do not count as words", () => {
  for (const count of [countText, frameCount]) assert.equal(count("a @@{red}ring@@ here and @@ink@@").words, 5);
});
