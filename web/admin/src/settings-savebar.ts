/**
 * The Save row of General and the option forms (Appearance, Plugins): a bar stuck to the bottom of the view that exists only while there are
 * unsaved edits (hidden otherwise, so it is out of the tab order). It never takes focus when it
 * appears. Discard sends the saved values up (`pb-discard`); `followDiscard` on the box draws the form again.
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

const redraws = new WeakMap<HTMLElement, (v: Record<string, string>) => void>();

/** Discard draws the form in `box` again from the saved values: one listener per box, however often the form loads (Try again after a failed load draws it once more). */
export function followDiscard<V extends Record<string, string>>(box: HTMLElement, draw: (v: V) => void): void {
  if (!redraws.has(box))
    box.addEventListener("pb-discard", (e) => {
      redraws.get(box)?.((e as CustomEvent<Record<string, string>>).detail);
      const head = box.querySelector<HTMLElement>("h2");
      if (head) head.tabIndex = -1;
      head?.focus();
    });
  redraws.set(box, draw as (v: Record<string, string>) => void);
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
      // An option form has no h2 (its headings are h3/h4, or none): its first heading, else the form itself.
      const form = !edits && !busy && el.contains(document.activeElement) ? el.closest("form") : null;
      const head = form ? (form.querySelector<HTMLElement>("h2") ?? form.querySelector<HTMLElement>("h3, h4") ?? form) : null;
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
