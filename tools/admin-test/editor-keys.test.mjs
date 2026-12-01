// The editor's Markdown commands and key table (web/admin/src/editor/commands.ts, keys.ts) on a
// plain EditorState: what each shortcut does to the text, and how a key is written per system.
// The keys themselves, IME composition and the sheet are driven in Chrome by
// tools/worker-test/editor-keys.test.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({
  stdin: {
    contents: `export * from ${JSON.stringify(new URL("web/admin/src/editor/commands.ts", root).pathname)};
      export { SHORTCUTS, keyLabel } from ${JSON.stringify(new URL("web/admin/src/editor/keys.ts", root).pathname)};
      export { headingsOf } from ${JSON.stringify(new URL("web/admin/src/editor/headings.ts", root).pathname)};
      export { EditorState, EditorSelection } from "@codemirror/state";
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
const { EditorState, EditorSelection } = m;

/** A state from text where `|` marks the caret and guillemets (\u00ab..\u00bb) a selection. */
function at(text) {
  const a = text.indexOf("\u00ab");
  if (a >= 0) {
    const b = text.indexOf("\u00bb") - 1;
    const doc = text.replace("\u00ab", "").replace("\u00bb", "");
    return EditorState.create({ doc, selection: EditorSelection.range(a, b), extensions: [EditorState.allowMultipleSelections.of(true), m.markdownLanguage] });
  }
  const c = text.indexOf("|");
  return EditorState.create({ doc: text.replace("|", ""), selection: { anchor: c }, extensions: [m.markdownLanguage] });
}
const run = (state, spec) => (spec ? state.update(spec).state.doc.toString() : null);

test("headings: Mod-Alt-1..4 set the level on every selected line, the same key again makes a paragraph", () => {
  assert.equal(run(at("S\u01b0\u01a1ng| s\u1edbm"), m.headingSpec(at("S\u01b0\u01a1ng| s\u1edbm"), 2, true)), "## S\u01b0\u01a1ng s\u1edbm");
  const s = at("## S\u01b0\u01a1ng| s\u1edbm");
  assert.equal(run(s, m.headingSpec(s, 2, true)), "S\u01b0\u01a1ng s\u1edbm");
  assert.equal(run(s, m.headingSpec(s, 4, true)), "#### S\u01b0\u01a1ng s\u1edbm");
  assert.equal(run(s, m.headingSpec(s, 0)), "S\u01b0\u01a1ng s\u1edbm");
  const two = at("\u00abM\u1ed9t\nHai\u00bb");
  assert.equal(run(two, m.headingSpec(two, 3, true)), "### M\u1ed9t\n### Hai");
});

test("lists and quotes: set on every selected line, replace another mark, number up, toggle off", () => {
  const s = at("\u00abTr\u00e0\n\nCh\u1ee3\n\u0110\u1ed3i\u00bb");
  assert.equal(run(s, m.prefixSpec(s, "- ")), "- Tr\u00e0\n\n- Ch\u1ee3\n- \u0110\u1ed3i");
  assert.equal(run(s, m.prefixSpec(s, "1. ")), "1. Tr\u00e0\n\n2. Ch\u1ee3\n3. \u0110\u1ed3i");
  const list = at("\u00ab- Tr\u00e0\n- Ch\u1ee3\u00bb");
  assert.equal(run(list, m.prefixSpec(list, "- ")), "Tr\u00e0\nCh\u1ee3");
  assert.equal(run(list, m.prefixSpec(list, "- [ ] ")), "- [ ] Tr\u00e0\n- [ ] Ch\u1ee3");
  assert.equal(run(list, m.prefixSpec(list, "> ")), "> Tr\u00e0\n> Ch\u1ee3");
  const nested = at("  - Tr\u00e0|");
  assert.equal(run(nested, m.prefixSpec(nested, "1. ")), "  1. Tr\u00e0");
  const numbered = at("\u00ab3. M\u1ed9t\n4. Hai\u00bb");
  assert.equal(run(numbered, m.prefixSpec(numbered, "1. ")), "M\u1ed9t\nHai");
});

test("code block: wraps the selected lines, removes a fence around them, empty line gets an empty fence", () => {
  const s = at("\u00ablet a = 1\nlet b = 2\u00bb");
  assert.equal(run(s, m.codeBlockSpec(s)), "```\nlet a = 1\nlet b = 2\n```");
  const inside = at("```\n\u00ablet a = 1\u00bb\n```");
  assert.equal(run(inside, m.codeBlockSpec(inside)), "let a = 1");
  const empty = at("Tr\u00ean\n|\nD\u01b0\u1edbi");
  const next = empty.update(m.codeBlockSpec(empty)).state;
  assert.equal(next.doc.toString(), "Tr\u00ean\n```\n\n```\nD\u01b0\u1edbi");
  assert.equal(next.doc.lineAt(next.selection.main.head).number, 3);
});

test("Tab in lists nests under the item above by its mark width; Shift-Tab returns; elsewhere Tab is not taken", () => {
  const s = at("- Tr\u00e0\n- Ch\u1ee3|");
  assert.equal(run(s, m.listIndentSpec(s, 1)), "- Tr\u00e0\n  - Ch\u1ee3");
  const n = at("1. Tr\u00e0\n2. Ch\u1ee3|");
  assert.equal(run(n, m.listIndentSpec(n, 1)), "1. Tr\u00e0\n   2. Ch\u1ee3");
  const back = at("- Tr\u00e0\n  - Ch\u1ee3\n    - \u0110\u1ed3i|");
  assert.equal(run(back, m.listIndentSpec(back, -1)), "- Tr\u00e0\n  - Ch\u1ee3\n  - \u0110\u1ed3i");
  const top = at("- Tr\u00e0|");
  assert.equal(run(top, m.listIndentSpec(top, 1)), "- Tr\u00e0");
  const task = at("- [ ] Tr\u00e0\n- [ ] Ch\u1ee3|");
  assert.equal(run(task, m.listIndentSpec(task, 1)), "- [ ] Tr\u00e0\n  - [ ] Ch\u1ee3");
  assert.equal(m.listIndentSpec(at("\u0110o\u1ea1n v\u0103n|"), 1), null);
});

test("typed marks wrap a selection; other text and empty selections are left to the editor", () => {
  const s = at("S\u01b0\u01a1ng \u00abs\u1edbm\u00bb mai");
  assert.equal(run(s, m.typeWrap(s, 6, 9, "*")), "S\u01b0\u01a1ng *s\u1edbm* mai");
  assert.equal(m.typeWrap(s, 6, 9, "a"), null);
  const c = at("S\u01b0\u01a1ng| s\u1edbm");
  assert.equal(m.typeWrap(c, 5, 5, "*"), null);
});

test("key labels: Apple symbols in Apple's order on a Mac, Ctrl+ words elsewhere", () => {
  assert.equal(m.keyLabel("Mod-Alt-1", true), "\u2325\u23181");
  assert.equal(m.keyLabel("Mod-Alt-1", false), "Ctrl+Alt+1");
  assert.equal(m.keyLabel("Mod-Shift-x", true), "\u21e7\u2318X");
  assert.equal(m.keyLabel("Mod-Shift-x", false), "Ctrl+Shift+X");
  assert.equal(m.keyLabel("Alt-ArrowUp", false), "Alt+\u2191");
  assert.equal(m.keyLabel("Mod-Enter", true), "\u2318\u21a9");
  assert.equal(m.keyLabel("Mod-/", false), "Ctrl+/");
});

test("the key table: no key twice, none of the browser's own (new tab, close, new window, address bar, reload, quit)", () => {
  const keys = m.SHORTCUTS.flatMap((s) => s.keys);
  assert.equal(new Set(keys).size, keys.length, "a key bound twice");
  for (const k of keys) assert.ok(!/^Mod-(Shift-)?[twnlrq]$/i.test(k), `${k} belongs to the browser`);
  for (const id of ["h1", "h2", "h3", "h4", "paragraph", "bold", "italic", "underline", "strike", "code", "codeblock", "list", "numbered", "task", "quote", "save", "publish", "preview", "find", "headings", "focus", "sheet"]) {
    assert.ok(m.SHORTCUTS.some((s) => s.id === id), `no shortcut for ${id}`);
  }
});

test("headings for the jump list: levels and text without marks, none from code blocks", () => {
  const s = at("# M\u1ed9t\n\n```\n# kh\u00f4ng\n```\n\n### Ba ##\n|");
  assert.deepEqual(
    m.headingsOf(s).map((x) => [x.level, x.text]),
    [
      [1, "M\u1ed9t"],
      [3, "Ba"],
    ],
  );
});
