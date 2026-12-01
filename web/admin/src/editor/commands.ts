/** Markdown edits the toolbar, bubble, keys and "/" menu share. */

import { EditorSelection, type EditorState, type TransactionSpec } from "@codemirror/state";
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

const PREFIX = /^(#{1,6} |> |- \[[ x]\] |- |\d+\. )/;

/** Sets the current line's block prefix (`> `, `- `, `## `...), or removes it if it is the same. */
export function linePrefix(view: EditorView, prefix: string): void {
  const line = view.state.doc.lineAt(view.state.selection.main.head);
  const m = line.text.match(PREFIX);
  const same = m?.[0] === prefix;
  view.dispatch({ changes: { from: line.from, to: line.from + (m ? m[0].length : 0), insert: same ? "" : prefix } });
  view.focus();
}

/** Heading level 1-3 for the current line; 0 makes it a paragraph. */
export function heading(view: EditorView, level: number): void {
  const line = view.state.doc.lineAt(view.state.selection.main.head);
  const m = line.text.match(/^#{1,6} /);
  view.dispatch({ changes: { from: line.from, to: line.from + (m ? m[0].length : 0), insert: level ? `${"#".repeat(level)} ` : "" } });
  view.focus();
}

/**
 * Inserts a block at `from..to` (the typed "/word" when it comes from the menu), on a line of
 * its own, with the cursor `cursor` characters into it.
 */
export function insertBlock(view: EditorView, text: string, cursor: number, from: number, to: number): void {
  const line = view.state.doc.lineAt(from);
  const sep = from > line.from && line.text.slice(0, from - line.from).trim() ? "\n\n" : "";
  view.dispatch({
    changes: { from, to, insert: sep + text },
    selection: { anchor: from + sep.length + cursor },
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
