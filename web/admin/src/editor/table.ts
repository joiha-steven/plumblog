/**
 * Markdown tables: Tab and Shift+Tab move between cells, aligning the columns as they go, as in
 * Typora and Obsidian. Table lines are set in the code font (cm.ts), so padded columns line up.
 */

import { syntaxTree } from "@codemirror/language";
import { EditorSelection, type EditorState, type TransactionSpec } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";

/**
 * Characters two columns wide in a monospace font: CJK, Hangul, full-width forms, and emoji drawn
 * as pictures (by default, or asked for with U+FE0F).
 */
const WIDE = /[\u1100-\u115f\u2e80-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe4f\uff00-\uff60\uffe0-\uffe6]|\p{Emoji_Presentation}|\ufe0f/u;
const MARK = /^\p{M}$/u;

let segmenter: Intl.Segmenter | null | undefined;
/**
 * What the eye sees as characters. Made on first use, so a browser without Intl.Segmenter (Safari
 * before 17.4, Firefox before 125) still opens the editor: there code points stand in, marks
 * skipped, and only a few emoji and joined letters align less well.
 */
function graphemes(s: string): string[] {
  if (segmenter === undefined) segmenter = typeof Intl.Segmenter === "function" ? new Intl.Segmenter() : null;
  if (segmenter) return Array.from(segmenter.segment(s), (x) => x.segment);
  return Array.from(s).filter((c) => !MARK.test(c));
}

/** Columns a cell takes in a monospace font: one per character as seen, two for a wide one. */
function width(s: string): number {
  let w = 0;
  for (const g of graphemes(s)) w += WIDE.test(g) ? 2 : 1;
  return w;
}

/** A row's cells, trimmed; `\|` is a pipe inside a cell, not a border. */
function cells(line: string): string[] {
  const parts = line.trim().split(/(?<!\\)\|/);
  if (parts[0]?.trim() === "") parts.shift();
  if (parts.length > 1 && parts[parts.length - 1]?.trim() === "") parts.pop();
  return parts.map((c) => c.trim());
}

const DELIM = /^:?-+:?$/;

/**
 * The table's lines with every column padded to its widest cell (at least three, as `---`). The
 * header sets the columns; cells past them (GFM hides those) stay at the row's end as typed.
 */
export function formatTable(lines: readonly string[]): string[] {
  const rows = lines.map(cells);
  const n = rows[0]?.length ?? 0;
  const widths = Array.from({ length: n }, (_, c) => Math.max(3, ...rows.filter((_, i) => i !== 1).map((r) => width(r[c] ?? ""))));
  return rows.map((r, i) => {
    const cols = widths.map((w, c) => (i === 1 ? delim(r[c] ?? "", w) : pad(r[c] ?? "", w)));
    return `| ${[...cols, ...r.slice(n)].join(" | ")} |`;
  });
}

/** What a table line starts with inside a quote or a list item: `>` marks and indentation. */
const PREFIX = /^(?:[ \x09]*>)*[ \x09]*/;

const pad = (s: string, w: number): string => s + " ".repeat(Math.max(0, w - width(s)));

/** A delimiter cell at width `w`, keeping its alignment colons. */
function delim(s: string, w: number): string {
  const d = DELIM.test(s) ? s : "-";
  const left = d.startsWith(":") ? ":" : "";
  const right = d.length > 1 && d.endsWith(":") ? ":" : "";
  return left + "-".repeat(w - left.length - right.length) + right;
}

/** Where each cell's text starts and ends in a formatted row. */
function spans(row: string): [number, number][] {
  const out: [number, number][] = [];
  let at = 1;
  for (const part of row.slice(1, -1).split(/(?<!\\)\|/)) {
    const text = part.trim();
    const from = at + 1;
    out.push([from, from + text.length]);
    at += part.length + 1;
  }
  return out;
}

/**
 * Tab (`dir` 1) or Shift+Tab (-1) in a table: the table aligned and the next or previous cell
 * selected, past the last cell a new row. Null outside a table, so Tab keeps its other uses.
 */
export function tableStep(state: EditorState, dir: 1 | -1): TransactionSpec | null {
  const head = state.selection.main.head;
  let node = syntaxTree(state).resolveInner(head, -1);
  while (node.name !== "Table" && node.parent) node = node.parent;
  if (node.name !== "Table" || state.selection.ranges.length > 1) return null;
  const { doc } = state;
  const first = doc.lineAt(node.from);
  const last = doc.lineAt(node.to);
  // Every line must start the same way (`> `, a list item's indent); else, as with a lazy quote
  // line, Tab is not a table key rather than risk moving the table out of its quote or list.
  const prefix = PREFIX.exec(first.text)?.[0] ?? "";
  const lines: string[] = [];
  for (let l = first.number; l <= last.number; l++) {
    const text = doc.line(l).text;
    if ((PREFIX.exec(text)?.[0] ?? "") !== prefix) return null;
    lines.push(text.slice(prefix.length));
  }
  const row = doc.lineAt(head).number - first.number;
  const before = doc.sliceString(doc.lineAt(head).from, head).slice(prefix.length);
  const pipes = before.split(/(?<!\\)\|/).length - 1;
  const col = Math.max(0, pipes - (before.trimStart().startsWith("|") ? 1 : 0));
  const out = formatTable(lines);
  const cols = spans(out[0] ?? "").length;
  let r = row === 1 ? 2 : row;
  let c = row === 1 ? (dir > 0 ? -1 : 0) : col + dir;
  if (c >= cols) [r, c] = [r === 0 ? 2 : r + 1, 0];
  if (c < 0) {
    if (r === 0 || (r === 2 && row === 1 && dir < 0)) [r, c] = [0, 0];
    else [r, c] = [r === 2 ? 0 : r - 1, cols - 1];
  }
  if (r >= out.length) out.push(formatTable([out[0] ?? "", out[1] ?? "", ""])[2] ?? "");
  // Positions in the new text: the lines before the target row, then the cell in it.
  let base = first.from;
  for (let i = 0; i < r; i++) base += prefix.length + (out[i] ?? "").length + 1;
  base += prefix.length;
  const [from, to] = spans(out[r] ?? "")[c] ?? [2, 2];
  const insert = out.map((l) => prefix + l).join("\n");
  return {
    changes: insert === doc.sliceString(first.from, last.to) ? [] : { from: first.from, to: last.to, insert },
    selection: EditorSelection.range(base + from, base + to),
    scrollIntoView: true,
    userEvent: "input.table",
  };
}

/** Runs Tab (1) or Shift+Tab (-1) as a table key; false outside a table. */
export function tableKey(view: EditorView, dir: 1 | -1): boolean {
  const spec = tableStep(view.state, dir);
  if (spec) view.dispatch(spec);
  return !!spec;
}
