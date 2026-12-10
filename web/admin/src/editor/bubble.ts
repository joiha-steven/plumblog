/** The selection bubble and the link prompt (both float over the selection), split out of index.ts. */

import type { EditorSelection } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { h } from "../dom";
import { type IconName, icon } from "../icons";
import { t } from "../i18n";
import { closePop, openPop, openPopEl } from "../ui";
import { link } from "./commands";
import { withKey } from "./keys";
import { roving } from "./roving";
import { toolName } from "./tools";

export interface BubbleCtx {
  view: () => EditorView;
  /** The text's host: the link popover's fallback anchor. */
  host: HTMLElement;
  /** The element the bubble is added to: inside the main landmark (axe region). */
  body: HTMLElement;
  /** Runs a tool; `btn` is the element that was pressed. */
  run: (id: string, btn?: HTMLElement) => void;
}

export interface Bubble {
  /** The selection the last table Tab made, until the writer moves it. */
  tabbed: EditorSelection | undefined;
  show(): void;
  hide(): void;
  /** For a popover opened from the bar: hides the bubble and says how to bring it back on close. */
  drop(anchor: Element): { onClose?: () => void };
  linkPrompt(v: EditorView, anchor?: HTMLElement): void;
}

export function createBubble(c: BubbleCtx): Bubble {
  let bubble: HTMLElement | undefined;
  const hideBubble = () => {
    bubble?.remove();
    bubble = undefined;
  };
  const showBubble = () => {
    const view = c.view();
    const r = view.state.selection.main;
    // A cell Tab selected (table.ts) is for typing over: no bubble covering the row above.
    if (self.tabbed?.eq(view.state.selection)) return hideBubble();
    // On touch screens the system's own menu sits on a selection and the bottom bar already
    // acts on it: a floating bubble would only fight them.
    if (r.empty || !view.hasFocus || matchMedia("(pointer: coarse)").matches) return hideBubble();
    // Not while a popover from the bar is open over this selection.
    const pop = openPopEl();
    if (pop && !bubble && !pop.classList.contains("slash")) return;
    const a = view.coordsAtPos(r.from);
    const b = view.coordsAtPos(r.to);
    if (!a || !b) return hideBubble();
    if (!bubble) {
      const items: [string, IconName][] = [
        ["bold", "bold"],
        ["italic", "italic"],
        ["highlight", "highlight"],
        ["strike", "strike"],
        ["code", "code"],
        ["link", "link"],
      ];
      bubble = h(
        "div",
        { class: "bubble", role: "toolbar", "aria-label": t("admin.editor.selection_bar") },
        ...items.map(([id, ic]) => h("button", { class: "ib", type: "button", "aria-label": toolName(id), title: withKey(toolName(id), id), "data-tool": id }, icon(ic))),
      );
      roving(bubble);
      bubble.addEventListener("mousedown", (e) => e.preventDefault());
      bubble.addEventListener("click", (e) => {
        const id = (e.target as Element).closest<HTMLElement>("[data-tool]")?.dataset["tool"];
        if (id) c.run(id, bubble);
      });
      c.body.append(bubble); // inside the main landmark (axe region)
    }
    const vw = document.documentElement.clientWidth;
    const w = bubble.offsetWidth;
    // Post settings open beside the text sits above the bubble (z-drawer > z-bubble): stop short of it.
    const edge = view.dom.closest(".ed")?.querySelector(".panel.beside")?.getBoundingClientRect().left ?? vw;
    const x = Math.max(16, Math.min((a.left + b.right) / 2 - w / 2, edge - w - 16));
    const y = a.top - bubble.offsetHeight - 10;
    bubble.style.left = `${x}px`;
    bubble.style.top = `${Math.max(8, y)}px`;
  };
  // A toolbar popover opened from the bar (not from the bubble) replaces the bubble: two floating bars
  // over one selection compete, and the popover may sit right where the bubble is.
  // When it closes with the selection still there and the text had focus, the text gets focus back and
  // the bubble returns, without reselecting. Deferred: closing because another popover opens is not that.
  const dropBubble = (anchor: Element): { onClose?: () => void } => {
    const view = c.view();
    if (bubble?.contains(anchor)) return {};
    hideBubble();
    if (!view.hasFocus) return {};
    return {
      onClose: () =>
        requestAnimationFrame(() => {
          if (openPopEl() || view.state.selection.main.empty) return;
          view.focus();
          showBubble();
        }),
    };
  };
  const linkPrompt = (v: EditorView, anchor?: HTMLElement) => {
    const r = v.state.selection.main;
    const at = v.coordsAtPos(r.from);
    hideBubble();
    const input = h("input", { class: "input", type: "url", id: "pb-link", placeholder: t("admin.editor.link_placeholder"), inputmode: "url", autocomplete: "off" });
    const formEl = h(
      "form",
      { class: "altpop" },
      h("label", { class: "label", for: "pb-link" }, t("admin.editor.link_to")),
      input,
      h(
        "div",
        { class: "btn-row end" },
        h("button", { type: "button", class: "btn quiet", onclick: () => (closePop(false), v.focus()) }, t("admin.common.cancel")),
        h("button", { type: "submit", class: "btn primary" }, t("admin.editor.link_apply")),
      ),
    );
    formEl.addEventListener("submit", (e) => {
      e.preventDefault();
      const url = input.value.trim();
      if (!url) return;
      closePop(false);
      link(v, r.from, r.to, url, t("admin.editor.link_text"));
    });
    const box = at ? new DOMRect(at.left, at.top, 0, at.bottom - at.top) : undefined;
    openPop(anchor ?? c.host, formEl, t("admin.editor.link_to"), box ? { at: box } : {});
  };
  const self: Bubble = { tabbed: undefined, show: showBubble, hide: hideBubble, drop: dropBubble, linkPrompt };
  return self;
}
