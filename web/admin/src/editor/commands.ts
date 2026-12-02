/** Markdown edits the toolbar, bubble, keys and "/" menu share. */

import { EditorSelection, type EditorState, type Line, type TransactionSpec } from "@codemirror/state";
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

/** Marks that wrap the selection when typed over it, as in Typora, Bear and Obsidian. */
const TYPE_WRAP = new Set(["*", "_", "`"]);

/**
 * Typing a mark over a selection wraps it (`*` twice makes bold) instead of replacing it: without
 * this, a `*` meant as emphasis silently deleted the selected words. Null when the input is anything
 * else, or when some range is empty, so ordinary typing is untouched.
 */
export function typeWrap(state: EditorState, from: number, to: number, text: string): TransactionSpec | null {
  const main = state.selection.main;
  if (!TYPE_WRAP.has(text) || from !== main.from || to !== main.to || state.selection.ranges.some((r) => r.empty)) return null;
  return {
    ...state.changeByRange((r) => ({
      changes: [
        { from: r.from, insert: text },
        { from: r.to, insert: text },
      ],
      range: EditorSelection.range(r.from + 1, r.to + 1),
    })),
    userEvent: "input.type",
  };
}

/** Marker colors, as the renderer names them (`HIGHLIGHT_COLORS`); the first needs no tag. */
export const HIGHLIGHTS = ["yellow", "green", "pink"] as const;
export type Highlight = (typeof HIGHLIGHTS)[number];

const OPEN_MARK = /==(?:\{([a-zA-Z]{1,16})\})?$/;

/** The color of the highlight the main selection sits in exactly (`==|text|==`), if any. */
export function highlightAt(view: EditorView): Highlight | undefined {
  const { state } = view;
  const r = state.selection.main;
  const m = state.sliceDoc(Math.max(0, r.from - 20), r.from).match(OPEN_MARK);
  if (!m || state.sliceDoc(r.to, r.to + 2) !== "==") return undefined;
  const name = m[1]?.toLowerCase() ?? HIGHLIGHTS[0];
  return HIGHLIGHTS.find((c) => c === name) ?? HIGHLIGHTS[0];
}

/**
 * Highlights each selection in `color` (`==text==`, `=={green}text==`). On text that is already
 * highlighted, the same color removes it and another color replaces the tag.
 */
export function highlight(view: EditorView, color: Highlight): void {
  const { state } = view;
  const open = color === HIGHLIGHTS[0] ? "==" : `=={${color}}`;
  view.dispatch(
    state.changeByRange((r) => {
      const m = state.sliceDoc(Math.max(0, r.from - 20), r.from).match(OPEN_MARK);
      if (m && state.sliceDoc(r.to, r.to + 2) === "==") {
        const at = r.from - m[0].length;
        if ((m[1]?.toLowerCase() ?? HIGHLIGHTS[0]) === color) {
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
          { from: r.to, insert: "==" },
        ],
        range: EditorSelection.range(r.from + open.length, r.to + open.length),
      };
    }),
  );
  view.focus();
}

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

/** Words for the counter: Markdown syntax and URLs do not count. */
export function countWords(text: string): number {
  return text
    .replace(/!\[[^\]]*\]\([^)]*\)|\]\([^)]*\)|==\{[a-zA-Z]{1,16}\}|[#>*_`~|[\]^:$=+-]+/g, " ")
    .split(/\s+/)
    .filter(Boolean).length;
}
