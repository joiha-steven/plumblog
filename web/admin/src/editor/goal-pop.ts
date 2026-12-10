/** The word goal popover, from the word count: saved with the post like a field (meta.ts). */

import { h } from "../dom";
import { num, t } from "../i18n";
import { closePop, openPop } from "../ui";
import { MAX_GOAL } from "./meta";

export interface GoalPop {
  /** The goal now set, or null. */
  current: () => number | null;
  /** The writer picked a different goal: store it like a field. */
  change: (goal: number | null) => void;
  /** Redraws the word count. */
  count: () => void;
}

export const openGoal = (anchor: HTMLElement, c: GoalPop): void => {
  const input = h("input", { class: "input", id: "goal-in", type: "text", inputmode: "numeric", autocomplete: "off", "aria-describedby": "goal-err" }) as HTMLInputElement;
  input.value = c.current() === null ? "" : String(c.current());
  const err = h("p", { class: "err", id: "goal-err", role: "alert", hidden: "" });
  const set = (goal: number | null) => {
    if (goal !== c.current()) c.change(goal);
    c.count();
    closePop();
  };
  const form = h(
    "form",
    { class: "goal-pop", novalidate: "" },
    h("label", { class: "label", for: "goal-in" }, t("admin.editor.goal.title")),
    input,
    err,
    h("p", { class: "hint" }, t("admin.editor.goal.hint")),
    h("div", { class: "goal-acts" }, c.current() === null ? null : h("button", { type: "button", class: "btn", onclick: () => set(null) }, t("admin.editor.goal.clear")), h("button", { type: "submit", class: "btn primary" }, t("admin.editor.goal.set"))),
  );
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    // Digits, or digits grouped by threes ("1,000", "1.000", "1 000"); never a decimal, so
    // "1.5" is not 15. Empty clears the goal.
    const v = input.value.trim();
    if (!v) return set(null);
    const goal = /^\d+$|^\d{1,3}(?:[.,\s\u00a0\u202f]\d{3})+$/.test(v) ? Number(v.replace(/\D/g, "")) : 0;
    if (goal >= 1 && goal <= MAX_GOAL) return set(goal);
    err.textContent = t("admin.editor.goal.invalid", { max: num(MAX_GOAL) });
    err.hidden = false;
    input.setAttribute("aria-invalid", "true");
    input.focus();
  });
  if (openPop(anchor, form, t("admin.editor.goal.title"), { below: true })) input.focus();
};
