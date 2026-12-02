/** The word count in the editor's header and phone status, a key that opens the word goal (index.ts). */

import { h } from "../dom";
import { num, t } from "../i18n";

/** The word count as a key that opens the word goal; with a goal, "433 / 1,000 words" and a bar. */
export function wordCount(textClass: string): { el: HTMLButtonElement; show(words: number, goal: number | null): void } {
  const text = h("span", { class: textClass });
  const fill = h("span", {});
  const bar = h("span", { class: "goal-bar" }, fill);
  const el = h("button", { type: "button", class: "goal", "aria-haspopup": "dialog", title: t("admin.editor.goal.tip") }, text, bar) as HTMLButtonElement;
  return {
    el,
    show(words, goal) {
      // A blank page has no reading time: "0 words, 1 min" would be wrong.
      text.textContent =
        goal === null
          ? words
            ? t("admin.editor.words", { count: words, minutes: num(Math.max(1, Math.round(words / 220))) })
            : t("admin.editor.words_none")
          : words > goal
            ? t("admin.editor.goal.over", { count: words - goal })
            : words === goal
              ? t("admin.editor.goal.reached")
              : t("admin.editor.goal.progress", { count: words, goal });
      bar.hidden = goal === null;
      fill.style.width = goal === null ? "" : `${Math.min(100, (words / goal) * 100)}%`;
      el.classList.toggle("reached", goal !== null && words >= goal);
    },
  };
}
