/**
 * General's Save row: a bar stuck to the bottom of the view that exists only while there are
 * unsaved edits (hidden otherwise, so it is out of the tab order). It never takes focus when it
 * appears. Discard hands the saved values to settings.ts (`pb-discard`), which draws the form again.
 */

import { h } from "./dom";
import { t } from "./i18n";
import { toast } from "./ui";

export interface SaveBar {
  el: HTMLElement;
  /** `edits`: unsaved changes exist; `busy`: a save is running. */
  sync(edits: boolean, busy: boolean): void;
}

/** Drops the scroll padding a showing bar left on the page's scroll box (a new section, or a form drawn again). */
export function clearBarPadding(): void {
  document.querySelector<HTMLElement>(".main")?.style.removeProperty("scroll-padding-bottom");
}

export function saveBar(save: HTMLElement, status: HTMLElement, saved: () => Record<string, string>): SaveBar {
  clearBarPadding();
  const discard = h("button", { class: "btn", type: "button" }, t("admin.settings.discard"));
  discard.addEventListener("click", () => el.dispatchEvent(new CustomEvent("pb-discard", { bubbles: true, detail: { ...saved() } })));
  const el = h("div", { class: "sec save-bar", hidden: true }, h("div", { class: "btn-row" }, save, discard, status));
  // The padding goes with the form: another screen drawn into the same scroll box must not keep it.
  let gone: MutationObserver | undefined;
  return {
    el,
    sync(edits, busy) {
      discard.disabled = busy;
      // The bar goes with the last edit: the confirmation outlives it as a toast.
      if (!edits && !busy && !el.hidden && status.textContent === t("admin.settings.saved")) toast(status.textContent);
      // Hiding the bar under the keyboard's focus would drop it to <body>: it moves to the form's first heading instead.
      const head = !edits && !busy && el.contains(document.activeElement) ? el.closest("form")?.querySelector<HTMLElement>("h2") : null;
      if (head) {
        head.tabIndex = -1;
        head.focus({ preventScroll: true });
      }
      el.hidden = !edits && !busy;
      // The page's scroll box keeps the bar's height clear (a focused field scrolls above it, not under it). CSSOM, not an attribute: the CSP allows it.
      const box = el.closest<HTMLElement>(".main");
      if (el.hidden) box?.style.removeProperty("scroll-padding-bottom");
      else if (box) {
        box.style.setProperty("scroll-padding-bottom", `${el.offsetHeight}px`);
        gone ??= new MutationObserver(() => {
          if (el.isConnected) return;
          if (!box.querySelector(".save-bar:not([hidden])")) box.style.removeProperty("scroll-padding-bottom");
          gone?.disconnect();
        });
        gone.observe(box, { childList: true, subtree: true });
      }
    },
  };
}
