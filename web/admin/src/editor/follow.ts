/**
 * The writing side of scroll sync: which source line sits under the toolbar, and the way back
 * (decision 2026-12-14-preview-true-size). Positions are source lines, never percentages, so
 * pictures and headings that differ in height on the two sides do not pull them apart.
 */
import type { BlockInfo, EditorView } from "@codemirror/view";
import type { Place } from "./preview-logic";

export interface FollowOpts {
  write: HTMLElement;
  /** The toolbar stuck to the top of the pane: the text is read from under it. */
  tools: HTMLElement;
  view: () => EditorView;
  /** Whether the two panes are side by side. */
  on: () => boolean;
  send: (place: Place) => void;
}

/** After one side moves the other, the other's own scroll is an echo for this long. */
const ECHO_MS = 200;

export function createFollow(o: FollowOpts) {
  const { write } = o;
  /** Until when a scroll here, or a report from the preview, is an echo of our own move. */
  let quietHere = 0;
  let quietThere = 0;
  /** A key was pressed and the writer has not scrolled by hand since: the caret stays in view. */
  let typing = false;
  let queued = 0;
  const top = () => write.getBoundingClientRect().top + o.tools.offsetHeight;
  /** How far the text's start is below the reading height with the pane scrolled to the top. */
  const lead = (v: EditorView) => v.documentTop + write.scrollTop - top();

  /**
   * Where a line's text starts, from the document's top: below the space it keeps above itself (a
   * heading's), since the preview measures an element without its margin. The space is known only
   * for lines that are drawn.
   */
  function textTop(v: EditorView, block: BlockInfo): number {
    const node = v.domAtPos(block.from).node;
    const line = (node instanceof Element ? node : node.parentElement)?.closest(".cm-line");
    return block.top + (line ? parseFloat(getComputedStyle(line).paddingTop) || 0 : 0);
  }

  /** A block's text span, up to the next one's text, so lines and heights map both ways without a gap. */
  function span(v: EditorView, block: BlockInfo) {
    const doc = v.state.doc;
    const from = textTop(v, block);
    const to = block.to < doc.length ? textTop(v, v.lineBlockAt(block.to + 1)) : block.bottom;
    const first = doc.lineAt(block.from).number;
    return { from, height: to - from || 1, first, count: doc.lineAt(block.to).number - first + 1 };
  }

  function lineAt(v: EditorView, y: number): number {
    const h = y - v.documentTop;
    if (h < 0) {
      const start = lead(v);
      return start > 0 ? Math.max(0, 1 + (y - v.documentTop) / start) : 0;
    }
    let block = v.lineBlockAtHeight(h);
    // In the space above a line's text the line before it still runs.
    if (block.from > 0 && h < textTop(v, block)) block = v.lineBlockAt(block.from - 1);
    const s = span(v, block);
    return s.first + s.count * Math.min(1, Math.max(0, (h - s.from) / s.height));
  }

  function place(): Place | undefined {
    if (!o.on()) return undefined;
    const v = o.view();
    const y = top();
    const see = typing ? v.state.doc.lineAt(v.state.selection.main.head).number : undefined;
    quietThere = Date.now() + ECHO_MS;
    return { line: lineAt(v, y), y, ...(see === undefined ? {} : { see }) };
  }

  const push = () => {
    const p = place();
    if (p) o.send(p);
  };

  /** The pane's scroll position that puts `line` at the reading height. */
  function target(v: EditorView, line: number): number {
    if (line < 1) return line * Math.max(0, lead(v));
    const doc = v.state.doc;
    const n = Math.min(Math.floor(line), doc.lines);
    const at = span(v, v.lineBlockAt(doc.line(n).from));
    return write.scrollTop + v.documentTop + at.from + Math.min(1, (line - at.first) / at.count) * at.height - top();
  }

  function moved(line: number): void {
    if (!o.on() || Date.now() < quietThere) return;
    typing = false;
    quietHere = Date.now() + ECHO_MS;
    write.scrollTop = target(o.view(), line);
    // Lines off screen have estimated heights and no known heading space: the editor draws them
    // after this scroll, within a couple of frames, and then they are measured.
    const settle = (left: number) =>
      requestAnimationFrame(() => {
        quietHere = Date.now() + ECHO_MS;
        write.scrollTop = target(o.view(), line);
        if (left > 1) settle(left - 1);
      });
    settle(3);
  }

  const schedule = () => {
    queued ||= requestAnimationFrame(() => {
      queued = 0;
      push();
    });
  };
  write.addEventListener(
    "scroll",
    () => {
      if (Date.now() >= quietHere) schedule();
    },
    { passive: true },
  );
  const byKey = () => {
    typing = true;
  };
  const byHand = () => {
    typing = false;
    quietHere = 0;
  };
  write.addEventListener("keydown", byKey, true);
  write.addEventListener("input", byKey, true);
  for (const e of ["wheel", "touchstart", "pointerdown"]) write.addEventListener(e, byHand, { passive: true });
  // A new width (the divider, the window) moves every line.
  const resize = typeof ResizeObserver === "function" ? new ResizeObserver(schedule) : undefined;
  resize?.observe(write);
  const dispose = () => {
    resize?.disconnect();
    cancelAnimationFrame(queued);
  };
  return { place, moved, dispose };
}
