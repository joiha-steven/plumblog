// Markdown tables in the editor (web/admin/src/editor/table.ts), on a plain EditorState with the
// editor's Markdown language: aligning the columns and Tab / Shift+Tab between cells. The keys in
// a real browser are in tools/worker-test/editor-keys.test.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({
  stdin: {
    contents: `export * from ${JSON.stringify(new URL("web/admin/src/editor/table.ts", root).pathname)};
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

const at = (marked) => {
  const c = marked.indexOf("|>");
  return EditorState.create({ doc: marked.replace("|>", ""), selection: { anchor: c }, extensions: markdownLanguage });
};
/** The text with `[...]` around the selection (`|>` for a caret). */
function show(state) {
  const r = state.selection.main;
  const d = state.doc.toString();
  return r.empty ? d.slice(0, r.head) + "|>" + d.slice(r.head) : d.slice(0, r.from) + "[" + d.slice(r.from, r.to) + "]" + d.slice(r.to);
}
const step = (state, dir) => {
  const spec = m.tableStep(state, dir);
  return spec ? state.update(spec).state : null;
};

test("a table's columns are padded to line up, by what each cell shows: accents, combining marks and wide characters", () => {
  assert.deepEqual(m.formatTable(["| Ng\u00e0y | S\u1ed1 ch\u1eef |", "|---|:-:|", "| Th\u1ee9 hai | 412 |"]), [
    "| Ng\u00e0y    | S\u1ed1 ch\u1eef |",
    "| ------- | :----: |",
    "| Th\u1ee9 hai | 412    |",
  ]);
  // NFD (a base letter and a combining mark) is one column; a wide character is two.
  assert.deepEqual(m.formatTable(["| mu\u031b | \u65e5 |", "| - | - |", "| ab | x |"]), ["| mu\u031b  | \u65e5  |", "| --- | --- |", "| ab  | x   |"]);
  // A short row gets its missing cells; an escaped pipe stays inside its cell.
  assert.deepEqual(m.formatTable(["a | b", "--|--", "x \\| y"]), ["| a      | b   |", "| ------ | --- |", "| x \\| y |     |"]);
});

test("Tab aligns the table and selects the next cell; past the last cell it adds a row", () => {
  let s = at("| a |> | b |\n|---|---|\n| c | d |");
  s = step(s, 1);
  assert.equal(show(s), "| a   | [b]   |\n| --- | --- |\n| c   | d   |");
  s = step(s, 1);
  assert.equal(show(s), "| a   | b   |\n| --- | --- |\n| [c]   | d   |");
  s = step(step(s, 1), 1);
  assert.equal(show(s), "| a   | b   |\n| --- | --- |\n| c   | d   |\n| |>    |     |");
});

test("Shift+Tab selects the cell before, over the delimiter row; the first cell stays put", () => {
  let s = at("| a | b |\n|---|---|\n| c |> | d |");
  s = step(s, -1);
  assert.equal(show(s), "| a   | [b]   |\n| --- | --- |\n| c   | d   |");
  s = step(step(s, -1), -1);
  assert.equal(show(s), "| [a]   | b   |\n| --- | --- |\n| c   | d   |");
});

test("outside a table Tab is not a table key", () => {
  assert.equal(m.tableStep(at("- a|>"), 1), null);
  assert.equal(m.tableStep(at("a | b|>"), 1), null);
});

test("a table in a quote or a list item keeps its prefix on every line", () => {
  let s = at("> | a | b |\n> | --- | --- |\n> | x |> | yy |");
  s = step(s, 1);
  assert.equal(show(s), "> | a   | b   |\n> | --- | --- |\n> | x   | [yy]  |");
  s = at("- item\n\n  | a | b |\n  | --- | --- |\n  | x |> | yy |");
  s = step(s, 1);
  assert.equal(show(s), "- item\n\n  | a   | b   |\n  | --- | --- |\n  | x   | [yy]  |");
  s = at("> > | a | b |\n> > |---|---|\n> > | x |> | y |");
  s = step(step(s, 1), 1);
  assert.equal(show(s), "> > | a   | b   |\n> > | --- | --- |\n> > | x   | y   |\n> > | |>    |     |");
});

test("the header sets the columns: extra cells in a row stay at its end, unpadded", () => {
  assert.deepEqual(m.formatTable(["| a | b |", "|---|---|", "| x | y | hidden |"]), ["| a   | b   |", "| --- | --- |", "| x   | y   | hidden |"]);
});

test("emoji drawn as pictures count two columns, with or without U+FE0F", () => {
  assert.deepEqual(m.formatTable(["| \u2705 | \u2600\ufe0f |", "|---|---|", "| ab | cd |"]), ["| \u2705  | \u2600\ufe0f  |", "| --- | --- |", "| ab  | cd  |"]);
});

test("without Intl.Segmenter the module still loads and aligns by code point", async () => {
  const saved = Intl.Segmenter;
  delete Intl.Segmenter;
  try {
    const n = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text + "\n// no segmenter").toString("base64")}`);
    assert.deepEqual(n.formatTable(["| Ng\u00e0y |", "|---|", "| mu\u031b |"]), ["| Ng\u00e0y |", "| ---- |", "| mu\u031b   |"]);
  } finally {
    Intl.Segmenter = saved;
  }
});
