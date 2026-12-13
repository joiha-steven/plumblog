/** Markdown edits the toolbar, bubble, keys and "/" menu share. */

import { EditorSelection, type EditorState, type Line, RangeSet, RangeValue, StateEffect, StateField, type TransactionSpec } from "@codemirror/state";
import { deleteMarkupBackward } from "@codemirror/lang-markdown";
import type { EditorView } from "@codemirror/view";

/** Wraps each selection in `open`/`close`, or unwraps it when it already is. */
export function wrap(view: EditorView, open: string, close = open): void {
  const { state } = view;
  view.dispatch(
    state.changeByRange((r) => {
      const text = state.sliceDoc(r.from, r.to);
      if (text.startsWith(open) && text.endsWith(close) && text.length >= open.length + close.length) {
        return {
          changes: { from: r.from, to: r.to, insert: text.slice(open.length, text.length - close.length) },
          range: EditorSelection.range(r.from, r.to - open.length - close.length),
        };
      }
      const before = state.sliceDoc(r.from - open.length, r.from);
      const after = state.sliceDoc(r.to, r.to + close.length);
      if (before === open && after === close) {
        return {
          changes: [
            { from: r.from - open.length, to: r.from },
            { from: r.to, to: r.to + close.length },
          ],
          range: EditorSelection.range(r.from - open.length, r.to - open.length),
        };
      }
      return {
        changes: [
          { from: r.from, insert: open },
          { from: r.to, insert: close },
        ],
        range: EditorSelection.range(r.from + open.length, r.to + open.length),
      };
    }),
  );
  view.focus();
}

/**
 * What wraps a selection when typed over it, and its close: marks as in Typora, Bear and Obsidian
 * (twice doubles them: `**`, `~~`, `==`), brackets and quotes around the words. Not `[` or `]`:
 * Vietnamese keyboards (Unikey, EVKey) turn them into u-horn and o-horn by replacing what was
 * typed, which a wrap or a pair would leave behind.
 */
const TYPE_WRAP: Record<string, string> = { "*": "*", _: "_", "`": "`", "~": "~", "=": "=", $: "$", "(": ")", "{": "}", '"': '"' };

/**
 * Typing a mark over a selection wraps it (`*` twice makes bold) instead of replacing it: without
 * this, a `*` meant as emphasis silently deleted the selected words. Null when the input is anything
 * else, or when some range is empty, so ordinary typing is untouched.
 */
export function typeWrap(state: EditorState, from: number, to: number, text: string): TransactionSpec | null {
  const main = state.selection.main;
  const close = TYPE_WRAP[text];
  if (!close || from !== main.from || to !== main.to || state.selection.ranges.some((r) => r.empty)) return null;
  return {
    ...state.changeByRange((r) => ({
      changes: [
        { from: r.from, insert: text },
        { from: r.to, insert: close },
      ],
      range: EditorSelection.range(r.from + 1, r.to + 1),
    })),
    userEvent: "input.type",
  };
}

/** Opens that close themselves at an empty caret. Quotes and backticks are the same both ways. */
const PAIRS: Record<string, string> = { "(": ")", "{": "}", '"': '"', "`": "`" };
/** After the caret, where a close can go without landing inside the next word. */
const PAIR_BEFORE = /^(?:$|[\s)\]}.,;:!?])/;
/** A letter, digit or combining mark (Vietnamese pasted from macOS is decomposed: "u" + U+031B). */
const WORD = /[\p{L}\p{N}\p{M}]/u;

const addPair = StateEffect.define<number>({ map: (at, ch) => ch.mapPos(at) });
/**
 * Covers the close character itself, so deleting it deletes the mark (instead of a point drifting
 * onto the next character); text typed at either edge stays outside. As CodeMirror's closeBrackets.
 */
const closeMark = new (class extends RangeValue {
  override startSide = 1;
  override endSide = -1;
})();

/**
 * Closes this editor added itself, so typing one steps over it and Backspace on an empty pair takes
 * both; a close already in the text is never skipped. Forgotten once the caret leaves the line, as
 * CodeMirror's own closeBrackets does.
 */
export const autoPair = StateField.define<RangeSet<RangeValue>>({
  create: () => RangeSet.empty,
  update(set, tr) {
    set = set.map(tr.changes);
    for (const e of tr.effects) if (e.is(addPair)) set = set.update({ add: [closeMark.range(e.value, e.value + 1)] });
    if (tr.selection) {
      // Every cursor's line, not only the main one: several cursors pair on several lines.
      const lines = tr.selection.ranges.map((r) => tr.state.doc.lineAt(r.head));
      set = set.update({ filter: (from) => lines.some((l) => from >= l.from && from <= l.to) });
    }
    return set;
  },
});

/** Whether `at` holds a close this editor added. */
function added(state: EditorState, at: number): boolean {
  let found = false;
  state.field(autoPair, false)?.between(at, at + 1, (from, to) => {
    if (from === at && to === at + 1) found = true;
  });
  return found;
}

/**
 * What the editor does with one typed character, or null for a plain insert: a wrap over a
 * selection; an open that closes itself; or a close it added, stepped over. Every range must agree,
 * so several cursors never end up half paired.
 */
export function typeInput(state: EditorState, from: number, to: number, text: string): TransactionSpec | null {
  const wrapped = typeWrap(state, from, to, text);
  if (wrapped) return wrapped;
  const main = state.selection.main;
  if (from !== main.from || to !== main.to || state.selection.ranges.some((r) => !r.empty)) return null;
  const ranges = state.selection.ranges;
  const next = (at: number) => state.sliceDoc(at, at + 1);
  if (ranges.every((r) => next(r.head) === text && added(state, r.head))) {
    return { selection: EditorSelection.create(ranges.map((r) => EditorSelection.cursor(r.head + 1)), state.selection.mainIndex), userEvent: "input.type" };
  }
  const close = PAIRS[text];
  if (!close) return null;
  const pairs = (at: number) => {
    const before = state.sliceDoc(at - 1, at);
    return PAIR_BEFORE.test(state.sliceDoc(at, at + 1)) && (close !== text || (!WORD.test(before) && before !== text));
  };
  if (!ranges.every((r) => pairs(r.head))) return null;
  return {
    ...state.changeByRange((r) => ({
      changes: { from: r.head, insert: text + close },
      range: EditorSelection.cursor(r.head + 1),
      effects: addPair.of(r.head + 1),
    })),
    userEvent: "input.type",
  };
}

/** Backspace between an empty pair this editor added removes both halves; null otherwise. */
export function deletePairBackward(state: EditorState): TransactionSpec | null {
  const ranges = state.selection.ranges;
  const empty = (at: number) => {
    const open = state.sliceDoc(at - 1, at);
    return PAIRS[open] !== undefined && state.sliceDoc(at, at + 1) === PAIRS[open] && added(state, at);
  };
  if (!ranges.every((r) => r.empty && empty(r.head))) return null;
  return {
    ...state.changeByRange((r) => ({ changes: { from: r.head - 1, to: r.head + 1 }, range: EditorSelection.cursor(r.head - 1) })),
    userEvent: "delete.backward",
  };
}

/** Marker colors, as the renderer names them (`HIGHLIGHT_COLORS`); the first needs no tag. */
export const HIGHLIGHTS = ["yellow", "green", "pink", "orange", "blue"] as const;
export type Highlight = (typeof HIGHLIGHTS)[number];

/** Ring inks (`RING_COLORS`); the first needs no tag. */
export const RINGS = ["ink", "red"] as const;
export type Ring = (typeof RINGS)[number];

/** A delimiter that wraps text with an optional `{color}` tag: `==` highlights, `@@` rings. */
type Delim = "==" | "@@";
const openMark = (d: Delim): RegExp => new RegExp(`${d}(?:\\{([a-zA-Z]{1,16})\\})?$`);

/** The color of the mark the main selection sits in exactly (`==|text|==`), if any. */
function markAt<C extends string>(view: EditorView, d: Delim, colors: readonly C[]): C | undefined {
  const { state } = view;
  const r = state.selection.main;
  const m = state.sliceDoc(Math.max(0, r.from - 20), r.from).match(openMark(d));
  if (!m || state.sliceDoc(r.to, r.to + 2) !== d) return undefined;
  const name = m[1]?.toLowerCase() ?? colors[0];
  return colors.find((c) => c === name) ?? colors[0];
}

/**
 * Marks each selection in `color` (`==text==`, `=={green}text==`). On text that is already
 * marked, the same color removes it and another color replaces the tag.
 */
function mark<C extends string>(view: EditorView, d: Delim, colors: readonly C[], color: C): void {
  const { state } = view;
  const first = colors[0];
  const re = openMark(d);
  const open = color === first ? d : `${d}{${color}}`;
  view.dispatch(
    state.changeByRange((r) => {
      const m = state.sliceDoc(Math.max(0, r.from - 20), r.from).match(re);
      if (m && state.sliceDoc(r.to, r.to + 2) === d) {
        const at = r.from - m[0].length;
        if ((m[1]?.toLowerCase() ?? first) === color) {
          return {
            changes: [
              { from: at, to: r.from },
              { from: r.to, to: r.to + 2 },
            ],
            range: EditorSelection.range(at, r.to - m[0].length),
          };
        }
        const shift = open.length - m[0].length;
        return { changes: { from: at, to: r.from, insert: open }, range: EditorSelection.range(r.from + shift, r.to + shift) };
      }
      return {
        changes: [
          { from: r.from, insert: open },
          { from: r.to, insert: d },
        ],
        range: EditorSelection.range(r.from + open.length, r.to + open.length),
      };
    }),
  );
  view.focus();
}

export const highlightAt = (view: EditorView): Highlight | undefined => markAt(view, "==", HIGHLIGHTS);
export const highlight = (view: EditorView, color: Highlight): void => mark(view, "==", HIGHLIGHTS, color);
export const ringAt = (view: EditorView): Ring | undefined => markAt(view, "@@", RINGS);
export const ring = (view: EditorView, color: Ring): void => mark(view, "@@", RINGS, color);

/**
 * The lines the selection touches, each once, in order. A selection that ends at the start of a
 * line (a triple click, Shift+Down) does not take that line: nothing of it is selected.
 */
function selectedLines(state: EditorState): Line[] {
  const seen = new Set<number>();
  for (const r of state.selection.ranges) {
    const end = r.to > r.from && state.doc.lineAt(r.to).from === r.to ? r.to - 1 : r.to;
    const last = state.doc.lineAt(end).number;
    for (let n = state.doc.lineAt(r.from).number; n <= last; n++) seen.add(n);
  }
  return [...seen].sort((a, b) => a - b).map((n) => state.doc.line(n));
}

const apply = (view: EditorView, spec: TransactionSpec | null): boolean => {
  if (!spec) return false;
  view.dispatch(spec);
  view.focus();
  return true;
};

const HEADING = /^#{1,6} /;
/** A quote's marks (`> `, `> > `): a heading goes after them, inside the quote. */
const QUOTE_MARKS = /^\s*(?:>\s?)+/;
/** A list or task mark: a heading replaces it, since a list item cannot also be a heading here. */
const LIST_MARK = /^\s*(?:[-*+]|\d+[.)])(?: \[[ xX]\])? /;

/** Where a line's heading marks go, and what is there now (a list mark, a heading mark). */
function headingSlot(l: Line): { from: number; to: number; level: number } {
  const quote = l.text.match(QUOTE_MARKS)?.[0] ?? "";
  const list = quote ? "" : (l.text.match(LIST_MARK)?.[0] ?? "");
  const rest = l.text.slice(quote.length + list.length);
  const mark = rest.match(HEADING)?.[0] ?? "";
  const from = l.from + quote.length;
  return { from, to: from + list.length + mark.length, level: mark ? mark.length - 1 : 0 };
}

/**
 * Every selected line becomes a heading of `level` (0: a paragraph). With `toggle`, lines that
 * already are that level become paragraphs, so the same key turns it off. A list item loses its
 * mark (`- item` becomes `## item`, and a paragraph with 0); a quote keeps its `>` in front.
 */
export function headingSpec(state: EditorState, level: number, toggle = false): TransactionSpec {
  const slots = selectedLines(state).map(headingSlot);
  const all = toggle && level > 0 && slots.every((x) => x.level === level);
  const insert = all || !level ? "" : `${"#".repeat(level)} `;
  return { changes: slots.map(({ from, to }) => ({ from, to, insert })), userEvent: "input.format" };
}

export const heading = (view: EditorView, level: number, toggle = false): boolean => apply(view, headingSpec(view.state, level, toggle));

/** A list, task or quote mark after the line's indent; numbered marks keep their own number. */
const MARK = /^(\s*)(- \[[ xX]\] |[-*+] |\d+[.)] |> )?/;
const kind = (mark: string | undefined): string => (!mark ? "" : /^\d/.test(mark) ? "1. " : /^- \[/.test(mark) ? "- [ ] " : /^[-*+] /.test(mark) ? "- " : mark);

/**
 * Every selected line gets `prefix` ("- ", "1. ", "- [ ] ", "> "), replacing another list or quote
 * mark; if every line already has it, it is removed. Numbered lines count up from 1. Blank lines
 * in a multi-line selection are left alone.
 */
export function prefixSpec(state: EditorState, prefix: string): TransactionSpec {
  let lines = selectedLines(state);
  if (lines.length > 1) lines = lines.filter((l) => l.text.trim());
  const off = lines.length > 0 && lines.every((l) => kind(l.text.match(MARK)?.[2]) === prefix);
  let n = 0;
  return {
    changes: lines.map((l) => {
      const m = l.text.match(MARK) ?? ["", ""];
      const indent = m[1] ?? "";
      const insert = off ? "" : prefix === "1. " ? `${++n}. ` : prefix;
      return { from: l.from + indent.length, to: l.from + m[0].length, insert };
    }),
    userEvent: "input.format",
  };
}

export const linePrefixes = (view: EditorView, prefix: string): boolean => apply(view, prefixSpec(view.state, prefix));

/**
 * The selected lines inside a ``` fence, or the fence removed when the lines around the selection
 * are one. On an empty line, an empty fence with the caret inside.
 */
export function codeBlockSpec(state: EditorState): TransactionSpec {
  const lines = selectedLines(state);
  const first = lines[0];
  const last = lines[lines.length - 1];
  if (!first || !last) return {};
  const doc = state.doc;
  const above = first.number > 1 ? doc.line(first.number - 1) : null;
  const below = last.number < doc.lines ? doc.line(last.number + 1) : null;
  if (above && below && /^```/.test(above.text) && /^```\s*$/.test(below.text)) {
    return {
      changes: [
        { from: above.from, to: first.from },
        { from: last.to, to: below.to },
      ],
      userEvent: "input.format",
    };
  }
  if (lines.length === 1 && !first.text.trim()) {
    return { changes: { from: first.from, to: first.to, insert: "```\n\n```" }, selection: { anchor: first.from + 4 }, userEvent: "input.format" };
  }
  return {
    changes: [
      { from: first.from, insert: "```\n" },
      { from: last.to, insert: "\n```" },
    ],
    userEvent: "input.format",
  };
}

export const codeBlock = (view: EditorView): boolean => apply(view, codeBlockSpec(view.state));

const ITEM = /^(\s*)([-*+]|\d+[.)])( \[[ xX]\])? /;

/**
 * Tab (dir 1) nests list items under the item above, by that item's mark width (what Markdown
 * needs: 2 for "- ", 3 for "1. "); Shift-Tab (dir -1) moves them back to their parent's level.
 * Null when a selected line is not a list item, so Tab keeps its usual meaning there.
 */
export function listIndentSpec(state: EditorState, dir: 1 | -1): TransactionSpec | null {
  const lines = selectedLines(state);
  if (!lines.length || !lines.every((l) => ITEM.test(l.text))) return null;
  const changes: { from: number; to: number; insert: string }[] = [];
  for (const l of lines) {
    const indent = (l.text.match(ITEM)?.[1] ?? "").length;
    let target = indent;
    for (let n = l.number - 1; n >= 1; n--) {
      const above = state.doc.line(n).text;
      if (!above.trim()) continue;
      const m = above.match(ITEM);
      if (!m) break;
      const pi = (m[1] ?? "").length;
      if (dir === 1 && pi <= indent) {
        target = Math.max(indent, pi + (m[2] ?? "").length + 1);
        break;
      }
      if (dir === -1 && pi < indent) {
        target = pi;
        break;
      }
    }
    if (dir === -1 && target === indent) target = 0;
    if (target !== indent) changes.push({ from: l.from, to: l.from + indent, insert: " ".repeat(target) });
  }
  return { changes, userEvent: "input.indent" };
}

export const listIndent = (view: EditorView, dir: 1 | -1): boolean => {
  const spec = listIndentSpec(view.state, dir);
  // A list line that cannot move further still takes the key, so focus stays in the text.
  if (spec) view.dispatch(spec);
  return !!spec;
};

/**
 * Inserts a block at `from..to` (the typed "/word" when it comes from the menu), on a line of
 * its own, with the cursor `cursor` characters into it.
 */
/** Inserts a block at `from..to`, the caret `cursor` into it, selecting `select` characters from there. */
export function insertBlock(view: EditorView, text: string, cursor: number, from: number, to: number, select = 0): void {
  const line = view.state.doc.lineAt(from);
  const sep = from > line.from && line.text.slice(0, from - line.from).trim() ? "\n\n" : "";
  view.dispatch({
    changes: { from, to, insert: sep + text },
    selection: { anchor: from + sep.length + cursor, head: from + sep.length + cursor + select },
    scrollIntoView: true,
  });
  view.focus();
}

/** Replaces `from..to` with `[text](url)`, the selection's text or `fallback`. */
export function link(view: EditorView, from: number, to: number, url: string, fallback: string): void {
  const text = view.state.sliceDoc(from, to) || fallback;
  const insert = `[${text}](${url})`;
  view.dispatch({ changes: { from, to, insert }, selection: { anchor: from + insert.length } });
  view.focus();
}

/**
 * The editor's Backspace: on an empty pair it added, both halves go; at the start of a list item
 * or quote, the mark goes. Never during IME composition, like every key in keys.ts.
 */
export const backspace = (v: EditorView): boolean => {
  if (v.composing) return false;
  const spec = deletePairBackward(v.state);
  if (spec) v.dispatch(spec);
  return !!spec || deleteMarkupBackward(v);
};
