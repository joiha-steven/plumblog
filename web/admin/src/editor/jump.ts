/** "Jump to heading" (Mod-Shift-o): the post's headings in a filterable list; picking one moves the caret there. */

import { EditorView } from "@codemirror/view";
import { h } from "../dom";
import { t } from "../i18n";
import { closePop, openPop } from "../ui";
import { fold } from "./blocks";
import { headingsOf } from "./headings";

const LEVEL = ["", "H1", "H2", "H3", "H4", "H5", "H6"];

/** Opens the list under the caret; Enter or a click jumps, Escape returns to the text. */
export function openHeadings(view: EditorView, anchor: HTMLElement, at?: DOMRect): void {
  const all = headingsOf(view.state);
  let sel = 0;
  let shown = all;
  const input = h("input", {
    class: "input",
    type: "search",
    placeholder: t("admin.editor.jump.filter"),
    "aria-label": t("admin.editor.jump.filter"),
    autocomplete: "off",
    spellcheck: "false",
  }) as HTMLInputElement;
  const list = h("div", { role: "listbox", "aria-label": t("admin.editor.jump.title") });
  const draw = () => {
    const q = fold(input.value.trim());
    shown = all.filter((x) => !q || fold(x.text).includes(q));
    sel = Math.min(sel, Math.max(0, shown.length - 1));
    list.replaceChildren(
      ...(shown.length
        ? shown.map((x, i) =>
            h(
              "button",
              { class: `menu-item lv${x.level}`, type: "button", role: "option", "aria-selected": String(i === sel), "data-i": i, title: x.text },
              h("span", { class: "jump-lv" }, LEVEL[x.level]),
              h("span", { class: "jump-tx" }, x.text),
            ),
          )
        : [h("p", { class: "jump-none" }, all.length ? t("admin.editor.jump.no_match") : t("admin.editor.jump.none"))]),
    );
    list.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  };
  const go = (i: number) => {
    const x = shown[i];
    if (!x) return;
    closePop(false);
    view.dispatch({ selection: { anchor: x.pos }, effects: EditorView.scrollIntoView(x.pos, { y: "start", yMargin: 80 }) });
    view.focus();
  };
  input.addEventListener("input", () => ((sel = 0), draw()));
  input.addEventListener("keydown", (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (shown.length) sel = (sel + (e.key === "ArrowDown" ? 1 : -1) + shown.length) % shown.length;
      draw();
    } else if (e.key === "Enter") {
      e.preventDefault();
      go(sel);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closePop(false);
      view.focus();
    }
  });
  list.addEventListener("mousedown", (e) => e.preventDefault());
  list.addEventListener("click", (e) => {
    const i = (e.target as Element).closest<HTMLElement>("[data-i]")?.dataset["i"];
    if (i !== undefined) go(Number(i));
  });
  // Start on the heading the caret is under.
  const head = view.state.selection.main.head;
  sel = 0;
  all.forEach((x, i) => x.pos <= head && (sel = i));
  draw();
  openPop(anchor, h("div", { class: "jump" }, input, list), t("admin.editor.jump.title"), { below: true, cls: "slash jump-pop", ...(at ? { at } : {}) });
}
