/**
 * The post's outline in the left margin on wide screens: its headings, the caret's section marked,
 * a click jumps there. CSS hides it under 1200 px, in focus mode, split and preview.
 */

import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import { EditorView, type ViewUpdate } from "@codemirror/view";
import { h } from "../dom";
import { t } from "../i18n";
import { type Heading, headingsOf } from "./headings";

/** The outline's width (tokens.css --outline-w), its gap to the text (40 px, at least 24) and to the window edge. */
const WIDTH = 200;
const GAP = 40;
const MIN_GAP = 24;
const EDGE = 24;
/** Milliseconds of parsing per idle slice: well under a 50 ms long task. */
const SLICE = 20;
const HAS_IDLE = "requestIdleCallback" in window;

export interface Outline {
  /** After an editor update. */
  update(u: ViewUpdate): void;
  /** After a mode or layout change. */
  place(): void;
  /** When the editor leaves the page. */
  destroy(): void;
}

const same = (a: Heading, b: Heading) => a.level === b.level && a.text === b.text;

/** Builds the outline in `host`. */
export function mountOutline(view: EditorView, host: HTMLElement): Outline {
  const nav = h("nav", { class: "outline", "aria-label": t("admin.editor.outline.title") });
  const list = h("div", {});
  nav.append(h("p", { class: "outline-title" }, t("admin.editor.outline.title")), list);
  host.append(nav);
  let all: Heading[] = [];
  let shownKey: string | null = null;
  let timer = 0;
  let slice = 0;
  let current = -1;

  const mark = () => {
    const head = view.state.selection.main.head;
    let i = -1;
    while (i + 1 < all.length && (all[i + 1]?.pos ?? Infinity) <= head) i++;
    if (i === current) return;
    current = i;
    list.querySelectorAll("button").forEach((b, n) => b.setAttribute("aria-current", String(n === i)));
  };
  const jump = (x: Heading, nth: number) => {
    // Headings may have moved since the list was drawn: find this one again by level, text and which repeat it is.
    read();
    const at = all.filter((y) => same(x, y))[nth]?.pos;
    if (at === undefined) return;
    view.dispatch({ selection: { anchor: at }, effects: EditorView.scrollIntoView(at, { y: "start", yMargin: 80 }) });
    view.focus();
  };
  /** `parse`: false reads only the tree parsed so far (the editor is opening) and parses on later. */
  const read = (parse = true) => {
    cancelSlice();
    const state = view.state;
    // CodeMirror stops parsing 100k characters past the viewport, so a long post's last headings would be
    // missing: parse on to the end in short slices while the page is idle, and use what is parsed meanwhile.
    const full = parse ? ensureSyntaxTree(state, state.doc.length, SLICE) : null;
    all = headingsOf(state, full ?? syntaxTree(state));
    if (!full) slice = idle(() => read());
    const key = all.map((x) => `${x.level} ${x.text}`).join("\n");
    if (key !== shownKey) {
      shownKey = key;
      current = -1;
      list.replaceChildren(
        ...(all.length
          ? all.map((x, n) => {
              const nth = all.slice(0, n).filter((y) => same(x, y)).length;
              return h("button", { type: "button", class: `outline-item outline-l${Math.min(3, x.level)}`, title: x.text, onclick: () => jump(x, nth) }, x.text);
            })
          : [h("p", { class: "outline-none" }, t("admin.editor.outline.none"))]),
      );
    }
    mark();
  };
  const cancelSlice = () => {
    if (!slice) return;
    if (HAS_IDLE) cancelIdleCallback(slice);
    else clearTimeout(slice);
    slice = 0;
  };
  // Left of the text column, or not at all where the margin is too narrow (the settings panel open).
  const place = () => {
    const text = view.contentDOM.getBoundingClientRect().left;
    const left = Math.max(EDGE, text - GAP - WIDTH);
    nav.style.left = `${left}px`;
    nav.classList.toggle("no-room", text - left - WIDTH < MIN_GAP);
    // Shown only once placed: drawn first at its unplaced spot and then moved, it was a layout shift.
    nav.classList.add("placed");
  };
  const resize = new ResizeObserver(place);
  resize.observe(host);
  read(false);
  requestAnimationFrame(place);
  return {
    update(u) {
      // A doc change, or the background parse reaching further: read the headings when the writer pauses.
      if (u.docChanged || syntaxTree(u.startState) !== syntaxTree(u.state)) {
        clearTimeout(timer);
        timer = window.setTimeout(() => read(), 250);
      } else if (u.selectionSet) mark();
    },
    place: () => requestAnimationFrame(place),
    destroy() {
      resize.disconnect();
      clearTimeout(timer);
      cancelSlice();
    },
  };
}

/** Runs `f` when the page is idle (Safari has no requestIdleCallback: soon after). */
function idle(f: () => void): number {
  return HAS_IDLE ? requestIdleCallback(f, { timeout: 500 }) : window.setTimeout(f, 50);
}
