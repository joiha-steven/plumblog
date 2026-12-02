/**
 * The post's outline in the left margin on wide screens: its headings, the caret's section marked,
 * a click jumps there. CSS hides it under 1200 px, in focus mode, split and preview.
 */

import { syntaxTree } from "@codemirror/language";
import { EditorView } from "@codemirror/view";
import { h } from "../dom";
import { t } from "../i18n";
import { type Heading, headingsOf } from "./headings";

/** The outline's width (tokens.css --outline-w), its gap to the text (40 px, at least 24) and to the window edge. */
const WIDTH = 200;
const GAP = 40;
const MIN_GAP = 24;
const EDGE = 24;

export interface Outline {
  /** After an editor update. */
  update(docChanged: boolean): void;
  /** After a mode or layout change. */
  place(): void;
}

/** Builds the outline in `host`. */
export function mountOutline(view: EditorView, host: HTMLElement): Outline {
  const nav = h("nav", { class: "outline", "aria-label": t("admin.editor.outline.title") });
  const list = h("div", {});
  nav.append(h("p", { class: "outline-title" }, t("admin.editor.outline.title")), list);
  host.append(nav);
  let all: Heading[] = [];
  let shownKey: string | null = null;
  let timer = 0;
  let current = -1;

  const mark = () => {
    const head = view.state.selection.main.head;
    let i = -1;
    while (i + 1 < all.length && (all[i + 1]?.pos ?? Infinity) <= head) i++;
    if (i === current) return;
    current = i;
    list.querySelectorAll("button").forEach((b, n) => b.setAttribute("aria-current", String(n === i)));
  };
  const read = () => {
    // The tree parsed so far, not a forced full parse: this runs while the writer types.
    all = headingsOf(view.state, syntaxTree(view.state));
    const key = all.map((x) => `${x.level} ${x.text}`).join("\n");
    if (key !== shownKey) {
      shownKey = key;
      current = -1;
      list.replaceChildren(
        ...(all.length
          ? all.map((x, n) =>
              h(
                "button",
                {
                  type: "button",
                  class: `outline-item lv${Math.min(3, x.level)}`,
                  title: x.text,
                  onclick: () => {
                    // Positions read before the last keystrokes may be stale: read them now.
                    read();
                    const at = all[n]?.pos ?? x.pos;
                    view.dispatch({ selection: { anchor: at }, effects: EditorView.scrollIntoView(at, { y: "start", yMargin: 80 }) });
                    view.focus();
                  },
                },
                x.text,
              ),
            )
          : [h("p", { class: "outline-none" }, t("admin.editor.outline.none"))]),
      );
    }
    mark();
  };
  // Left of the text column, or not at all where the margin is too narrow (the settings panel open).
  const place = () => {
    const text = view.contentDOM.getBoundingClientRect().left;
    const left = Math.max(EDGE, text - GAP - WIDTH);
    nav.style.left = `${left}px`;
    nav.classList.toggle("no-room", text - left - WIDTH < MIN_GAP);
  };
  new ResizeObserver(place).observe(host);
  read();
  requestAnimationFrame(place);
  return {
    update(docChanged) {
      if (!docChanged) return mark();
      // Headings change rarely while typing: read them when the writer pauses.
      clearTimeout(timer);
      timer = window.setTimeout(read, 250);
    },
    place: () => requestAnimationFrame(place),
  };
}
