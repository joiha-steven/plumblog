/**
 * The questions in a package's row, and what is said before someone else's code starts to run on the blog (decision
 * 2026-12-31-package-code-consent): asked by Use (index.ts) and by a plugin's switch (options/plugins.ts, which loads
 * this with the `packages` texts when an uploaded plugin is switched on).
 */

import { h } from "../dom";
import { t } from "../i18n";
import { closePop, openPop } from "../ui";

export interface Question {
  title: string;
  hints: string[];
  yes: string;
  run: (msg: HTMLElement) => void;
  danger?: boolean;
  /** Called once it has closed, answered or not. */
  onClose?: () => void;
}

/** A question in the row, for the switches that need one. */
export function ask(anchor: HTMLElement, q: Question): void {
  askLines(anchor, [h("strong", {}, q.title), ...q.hints.map((text) => h("p", { class: "hint" }, text))], q);
}

/** The question with its own lines (what a plugin version adds, update.ts addedLines). */
export function askLines(anchor: HTMLElement, lines: HTMLElement[], q: Omit<Question, "title" | "hints">): void {
  const msg = h("div", { class: "auth-alert", role: "alert" });
  const go = h("button", { class: q.danger ? "btn danger" : "btn primary", type: "button", onclick: () => q.run(msg) }, q.yes);
  openPop(
    anchor,
    h(
      "div",
      { class: "confirm" },
      h("div", { class: "confirm-q" }, ...lines),
      msg,
      h("div", { class: "btn-row end" }, h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel")), go),
    ),
    q.yes,
    q.onClose ? { onClose: q.onClose } : {},
  );
}

/** What `id`'s code can do; true of a package that turns out to have none, as nothing here looks inside. */
const codeHint = (id: string): string => t("admin.packages.code_hint", { id });

/** The lines on `id`'s code; `background`: it has a background part (its row, above the question, says what that does). */
export const codeHints = (id: string, background: boolean): string[] => (background ? [codeHint(id), t("admin.packages.code_background", { id })] : [codeHint(id)]);

/** Before the switch of the uploaded plugin `name` goes on; `box` holds the switch and gives its place to the question. */
export function askSwitchOn(box: HTMLElement, name: string, background: boolean, run: () => void, onClose: () => void): void {
  ask(box, {
    title: t("admin.packages.code_q", { id: name }),
    hints: codeHints(name, background),
    yes: t("admin.packages.code_on"),
    run: () => (closePop(false), run()),
    onClose,
  });
}
