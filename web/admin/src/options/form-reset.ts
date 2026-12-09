/**
 * The option form's last row: "Reset all to defaults", its inline question, and `note`, where the
 * reset's result, the offline message and the theme's icon check show. It stays put while the
 * Save bar (settings-savebar.ts) shows only with unsaved edits: a reset needs no edit first.
 */

import { h } from "../dom";
import { t } from "../i18n";

export interface ResetRow {
  el: HTMLElement;
  resetAll: HTMLButtonElement;
  sure: HTMLButtonElement;
}

/** `run` resets every value; the question closes once it is done. */
export function resetRow(note: HTMLElement, run: () => Promise<void>): ResetRow {
  const resetAll = h("button", { class: "btn", type: "button" }, t("admin.options.reset_all"));
  const sure = h("button", { class: "btn danger", type: "button" }, t("admin.options.reset_all_yes"));
  const keep = h("button", { class: "btn", type: "button" }, t("admin.common.cancel"));
  const ask = h("div", { class: "btn-row", role: "group", "aria-label": t("admin.options.reset_all") }, h("span", { class: "hint" }, t("admin.options.reset_all_q")), sure, keep);
  ask.hidden = true;
  const actions = h("div", { class: "btn-row" }, resetAll, note);
  resetAll.addEventListener("click", () => {
    actions.hidden = true;
    ask.hidden = false;
    keep.focus();
  });
  const closeAsk = (): void => {
    ask.hidden = true;
    actions.hidden = false;
    resetAll.focus();
  };
  keep.addEventListener("click", closeAsk);
  sure.addEventListener("click", () => void run().then(closeAsk));
  // Not a section: it sits under the last one's rule, spaced like the sections themselves.
  return { el: h("div", { class: "reset-row" }, actions, ask), resetAll, sure };
}
