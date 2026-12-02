// What typing a mark, bracket or quote does in the editor (web/admin/src/editor/commands.ts), on a
// plain EditorState: wrapping a selection, closing a pair, stepping over the close, and Backspace
// on an empty pair. Typing in a real browser, IME composition included, is in tools/worker-test/editor-keys.test.mjs.
import assert from "node:assert/strict";
import { test } from "node:test";
import { build } from "esbuild";

const root = new URL("../../", import.meta.url);
const out = await build({
  stdin: {
    contents: `export * from ${JSON.stringify(new URL("web/admin/src/editor/commands.ts", root).pathname)};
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
const { EditorState, EditorSelection } = m;

/** A state from text where `|` is the caret and `[...]` a selection (one of either). */
function at(marked) {
  const a = marked.indexOf("[");
  if (a >= 0) {
    const b = marked.indexOf("]", a);
    const doc = marked.slice(0, a) + marked.slice(a + 1, b) + marked.slice(b + 1);
    return EditorState.create({ doc, selection: EditorSelection.range(a, b - 1), extensions: m.autoPair });
  }
  const c = marked.indexOf("|");
  return EditorState.create({ doc: marked.replace("|", ""), selection: { anchor: c }, extensions: m.autoPair });
}

/** The text with `|` at the caret or `[...]` around the selection. */
function show(state) {
  const r = state.selection.main;
  const d = state.doc.toString();
  return r.empty ? d.slice(0, r.head) + "|" + d.slice(r.head) : d.slice(0, r.from) + "[" + d.slice(r.from, r.to) + "]" + d.slice(r.to);
}

/** Types `text` as the browser would: our handler first, else a plain insert. */
function type(state, text) {
  for (const ch of text) {
    const r = state.selection.main;
    const spec = m.typeInput(state, r.from, r.to, ch);
    state = state.update(spec ?? { changes: { from: r.from, to: r.to, insert: ch }, selection: { anchor: r.from + ch.length }, userEvent: "input.type" }).state;
  }
  return state;
}

const backspace = (state) => {
  const spec = m.deletePairBackward(state);
  if (spec) return state.update(spec).state;
  const r = state.selection.main;
  return state.update({ changes: { from: r.head - 1, to: r.head }, selection: { anchor: r.head - 1 } }).state;
};

test("a bracket, quote or mark typed over a selection wraps it; twice doubles a mark", () => {
  for (const [ch, want] of [
    ["(", "([s\u01b0\u01a1ng])"],
    ["{", "{[s\u01b0\u01a1ng]}"],
    ['"', '"[s\u01b0\u01a1ng]"'],
    ["~", "~[s\u01b0\u01a1ng]~"],
    ["=", "=[s\u01b0\u01a1ng]="],
    ["$", "$[s\u01b0\u01a1ng]$"],
    ["*", "*[s\u01b0\u01a1ng]*"],
  ])
    assert.equal(show(type(at("[s\u01b0\u01a1ng]"), ch)), want, ch);
  assert.equal(show(type(at("[s\u01b0\u01a1ng]"), "~~")), "~~[s\u01b0\u01a1ng]~~");
  assert.equal(show(type(at("[s\u01b0\u01a1ng]"), "==")), "==[s\u01b0\u01a1ng]==");
});

test("[ and ] replace a selection as before: Vietnamese keyboards (Unikey, EVKey) turn them into \u01b0 and \u01a1", () => {
  assert.equal(show(type(at("[s\u01b0\u01a1ng]"), "[")), "[|");
  assert.equal(show(type(at("|"), "[")), "[|");
  assert.equal(show(type(at("a |"), "]")), "a ]|");
});

test("an opening bracket, quote or backtick closes itself before a space, punctuation or the line end", () => {
  assert.equal(show(type(at("|"), "(")), "(|)");
  assert.equal(show(type(at("x | y"), "{")), "x {|} y");
  assert.equal(show(type(at("n\u00f3i |."), '"')), 'n\u00f3i "|".');
  assert.equal(show(type(at("d\u00f9ng |"), "`")), "d\u00f9ng `|`");
  // Before a word it stays single: the close would land in the wrong place.
  assert.equal(show(type(at("|s\u01b0\u01a1ng"), "(")), "(|s\u01b0\u01a1ng");
  // A quote or backtick right after a letter is an apostrophe or a closing one, never a pair.
  assert.equal(show(type(at("s\u01b0\u01a1ng|"), '"')), 's\u01b0\u01a1ng"|');
  assert.equal(show(type(at("x|"), "`")), "x`|");
});

test("typing the close it added steps over it; a close it did not add is typed", () => {
  assert.equal(show(type(at("|"), "(a)")), "(a)|");
  assert.equal(show(type(at("|"), '"a"')), '"a"|');
  assert.equal(show(type(at("|)"), ")")), ")|)");
  // A code fence: the second backtick steps over, the third is plain (after a backtick).
  assert.equal(show(type(at("|"), "```")), "```|");
});

test("Backspace between an empty pair it added removes both; other Backspaces are untouched", () => {
  assert.equal(show(backspace(type(at("|"), "("))), "|");
  assert.equal(show(backspace(type(at("|"), '"'))), "|");
  assert.equal(m.deletePairBackward(at("(|)")), null);
  assert.equal(m.deletePairBackward(at("a|")), null);
});

test("leaving the line forgets the pairs it added", () => {
  let s = type(at("|"), "(");
  const end = s.doc.length;
  s = s.update({ changes: { from: end, insert: "\nb" }, selection: { anchor: end + 2 } }).state;
  s = s.update({ selection: { anchor: 1 } }).state;
  assert.equal(show(type(s, ")")), "()|)\nb");
});

test("with several selections, all wrap or all pair, or none", () => {
  const s = EditorState.create({ doc: "a b", selection: EditorSelection.create([EditorSelection.range(0, 1), EditorSelection.range(2, 3)]), extensions: [m.autoPair, EditorState.allowMultipleSelections.of(true)] });
  const spec = m.typeInput(s, 0, 1, "(");
  assert.equal(s.update(spec).state.doc.toString(), "(a) (b)");
  const c = EditorState.create({ doc: "x ", selection: EditorSelection.create([EditorSelection.cursor(0), EditorSelection.cursor(2)]), extensions: [m.autoPair, EditorState.allowMultipleSelections.of(true)] });
  // One cursor before a word, one at the end: no pair anywhere, so the typing stays as typed.
  assert.equal(m.typeInput(c, 0, 0, "("), null);
});

/** Types `text` at every cursor, as the browser would: our handler first, else a plain insert at each. */
function typeAll(state, text) {
  for (const ch of text) {
    const r = state.selection.main;
    const spec = m.typeInput(state, r.from, r.to, ch);
    state = state.update(spec ?? { ...state.changeByRange((x) => ({ changes: { from: x.from, to: x.to, insert: ch }, range: EditorSelection.cursor(x.from + ch.length) })), userEvent: "input.type" }).state;
  }
  return state;
}

test("with cursors on several lines, each line keeps its own pair: the close steps over on every one", () => {
  const s = EditorState.create({ doc: "a \nb ", selection: EditorSelection.create([EditorSelection.cursor(2), EditorSelection.cursor(5)]), extensions: [m.autoPair, EditorState.allowMultipleSelections.of(true)] });
  assert.equal(typeAll(s, "(").doc.toString(), "a ()\nb ()");
  assert.equal(typeAll(s, "()").doc.toString(), "a ()\nb ()");
});

test("deleting a close the editor added forgets it: the next ) typed is the writer's own", () => {
  let s = type(at("(note|)"), "(");
  assert.equal(show(s), "(note(|))");
  const r = s.selection.main;
  s = s.update({ changes: { from: r.head, to: r.head + 1 }, userEvent: "delete.forward" }).state;
  assert.equal(show(s), "(note(|)");
  assert.equal(show(type(s, ")")), "(note()|)");
});

test("a quote after a letter with a combining mark (NFD Vietnamese, as macOS pastes it) stays single", () => {
  assert.equal(show(type(at("mu\u031b|"), '"')), 'mu\u031b"|');
});

test("Backspace does nothing of its own while an input method is composing", () => {
  const state = type(at("|"), "(");
  const sent = [];
  const view = { composing: true, state, dispatch: (spec) => sent.push(spec) };
  assert.equal(m.backspace(view), false);
  assert.deepEqual(sent, []);
  view.composing = false;
  assert.equal(m.backspace(view), true);
  assert.equal(sent.length, 1);
});
