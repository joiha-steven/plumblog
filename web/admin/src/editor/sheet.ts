/** The shortcut sheet (Mod-/): every key from keys.ts, grouped, written for this system. */

import { h } from "../dom";
import { t } from "../i18n";
import { type Group, SHORTCUTS, keyLabel, shortcutName } from "./keys";

const GROUPS: readonly Group[] = ["text", "blocks", "lines", "find", "post"];

/** Opens the sheet as a modal dialog; Escape or the close button returns focus where it was. */
export function openSheet(): void {
  const back = document.activeElement as HTMLElement | null;
  const title = h("h2", { id: "pb-keys-title" }, t("admin.editor.keys.title"));
  const close = h("button", { type: "button", class: "btn quiet", onclick: () => dlg.close() }, t("admin.editor.keys.close"));
  const dlg = h(
    "dialog",
    { class: "keys", "aria-labelledby": "pb-keys-title" },
    h("div", { class: "keys-top" }, title, close),
    h(
      "div",
      { class: "keys-groups" },
      ...GROUPS.map((g) =>
        h(
          "section",
          {},
          // i18n: admin.editor.keys.group_text admin.editor.keys.group_blocks admin.editor.keys.group_lines admin.editor.keys.group_find admin.editor.keys.group_post
          h("h3", {}, t(`admin.editor.keys.group_${g}`)),
          h(
            "dl",
            {},
            ...SHORTCUTS.filter((s) => s.group === g).flatMap((s) => [
              h("dt", {}, shortcutName(s.id)),
              h("dd", {}, ...s.keys.map((k) => h("kbd", {}, keyLabel(k)))),
            ]),
          ),
        ),
      ),
    ),
  ) as HTMLDialogElement;
  dlg.addEventListener("close", () => {
    dlg.remove();
    back?.focus();
  });
  // A click on the backdrop (the dialog box itself, outside its content) closes it.
  dlg.addEventListener("click", (e) => {
    if (e.target === dlg) dlg.close();
  });
  document.body.append(dlg);
  dlg.showModal();
  close.focus();
}
