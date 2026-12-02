// What the editor tidies before each save (web/admin/src/editor/tidy.ts), on a plain EditorState
// with the editor's Markdown language: trailing spaces and lists whose bullet changes mid-way. The
// save itself (no undo step, no extra save) is driven in Chrome by tools/worker-test/editor-keys.test.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({
  stdin: {
    contents: `export * from ${JSON.stringify(new URL("web/admin/src/editor/tidy.ts", root).pathname)};
      export { EditorState } from "@codemirror/state";
      export { markdownLanguage } from "@codemirror/lang-markdown";`,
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
const { EditorState, markdownLanguage } = m;

/** The text after tidying (`lists`: Mod-s, bullets too); `|` marks the caret, whose line is left. */
function tidied(marked, lists = true) {
  const caret = marked.indexOf("|");
  const doc = marked.replace("|", "");
  const state = EditorState.create({ doc, selection: { anchor: Math.max(0, caret) }, extensions: markdownLanguage });
  const changes = m.tidyChanges(state, caret < 0 ? [] : [caret], lists);
  return state.update({ changes }).state.doc.toString();
}

test("trailing spaces and tabs go; two or more spaces before a line of text are a line break and stay", () => {
  assert.equal(tidied("S\u01b0\u01a1ng \nm\u00f9"), "S\u01b0\u01a1ng\nm\u00f9");
  assert.equal(tidied("S\u01b0\u01a1ng\t\nm\u00f9"), "S\u01b0\u01a1ng\nm\u00f9");
  assert.equal(tidied("S\u01b0\u01a1ng  \nm\u00f9"), "S\u01b0\u01a1ng  \nm\u00f9");
  // Before a blank line or at the end there is nothing to break to.
  assert.equal(tidied("S\u01b0\u01a1ng  \n\nm\u00f9   "), "S\u01b0\u01a1ng\n\nm\u00f9");
  assert.equal(tidied("a\n   \nb"), "a\n\nb");
});

test("code blocks and HTML keep every space", () => {
  for (const doc of ["```\nlet x = 1;   \n```", "a\n\n    code   \n\nb", "<div>  \n</div>"]) assert.equal(tidied(doc), doc);
});

test("a list whose bullet changes mid-way takes its first bullet; a blank line between lists is left", () => {
  assert.equal(tidied("- m\u1ed9t\n* hai\n+ ba"), "- m\u1ed9t\n- hai\n- ba");
  assert.equal(tidied("* [ ] m\u1ed9t\n- [x] hai"), "* [ ] m\u1ed9t\n* [x] hai");
  assert.equal(tidied("- m\u1ed9t\n\n* hai"), "- m\u1ed9t\n\n* hai");
  // A nested list is its own list: its bullet follows its own first item, not its parent's.
  assert.equal(tidied("- m\u1ed9t\n  * a\n  + b\n- hai"), "- m\u1ed9t\n  * a\n  * b\n- hai");
  // A list right after one with a nested list is still glued to the outer one.
  assert.equal(tidied("- m\u1ed9t\n  * a\n* hai"), "- m\u1ed9t\n  * a\n- hai");
  // Numbered lists and text that only looks like a list are left.
  assert.equal(tidied("1. m\u1ed9t\n2) hai"), "1. m\u1ed9t\n2) hai");
});

test("an autosave only deletes (trailing spaces): bullets wait for Mod-s, so undo never leaves one behind", () => {
  assert.equal(tidied("- a \n* b", false), "- a\n* b");
});

test("the line the caret is on is never touched: it is being typed", () => {
  assert.equal(tidied("S\u01b0\u01a1ng |\nm\u00f9 "), "S\u01b0\u01a1ng \nm\u00f9");
  assert.equal(tidied("- a\n* b|"), "- a\n* b");
});

test("a tidy text gives no change", () => {
  const state = EditorState.create({ doc: "# Ti\u00eau \u0111\u1ec1\n\n- a\n- b\n\nD\u00f2ng  \nhai", extensions: markdownLanguage });
  assert.deepEqual(m.tidyChanges(state, [], true), []);
});

test("a trailing space after a backslash stays: without it the backslash would make a line break", () => {
  assert.equal(tidied("a\\ \nb"), "a\\ \nb");
  // An escaped backslash before the space is text: the space goes as usual.
  assert.equal(tidied("a\\\\ \nb"), "a\\\\\nb");
});

test("inline code over two lines and <? ?> blocks keep their spaces; a line that only ends after inline code is tidied", () => {
  for (const doc of ["`x \ny`", "<?php \n?>"]) assert.equal(tidied(doc), doc);
  assert.equal(tidied("`x` \nb"), "`x`\nb");
});

test("Mod-s never turns a list item into a divider: `* ---` keeps its bullet", () => {
  assert.equal(tidied("- a\n* ---"), "- a\n* ---");
  assert.equal(tidied("- a\n* b"), "- a\n- b");
});
