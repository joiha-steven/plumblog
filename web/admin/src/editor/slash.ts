/** The "/" block menu (docs/architecture/admin-editor.md): typed at a line start or after a space, it lists the blocks. */

import type { EditorView, ViewUpdate } from "@codemirror/view";
import { h } from "../dom";
import { icon } from "../icons";
import { t } from "../i18n";
import { closePop, openPop, openPopEl } from "../ui";
import { BLOCKS, type Block, blockName, fold } from "./blocks";

export interface Slash {
  active(): boolean;
  /** Moves the selection by `d` (wrapping); false when the menu is not open. */
  move(d: 1 | -1): boolean;
  /** Runs the selected block; false when the menu is not open. */
  run(): boolean;
  close(): void;
  /** After a text edit: opens, redraws or closes the menu. */
  update(u: ViewUpdate, typed: boolean): void;
}

export function createSlash(view: () => EditorView, host: HTMLElement): Slash {
  let slash: { from: number; sel: number; items: Block[] } | undefined;
  const closeSlash = () => {
    if (!slash) return;
    slash = undefined;
    closePop(false);
  };
  const drawSlash = () => {
    if (!slash) return;
    const v = view();
    const q = fold(v.state.sliceDoc(slash.from + 1, v.state.selection.main.head));
    slash.items = BLOCKS.filter((b) => !q || fold(`${blockName(b)} ${b.id}`).includes(q));
    if (!slash.items.length) return closeSlash();
    slash.sel = Math.min(slash.sel, slash.items.length - 1);
    const s = slash;
    const list = h(
      "div",
      { role: "listbox", "aria-label": t("admin.editor.blocks") },
      ...s.items.map((b, i) =>
        h(
          "button",
          { class: "menu-item", type: "button", role: "option", "aria-selected": String(i === s.sel), "data-i": i },
          h("span", { class: "ico" }, icon(b.icon)),
          h("span", {}, blockName(b)),
        ),
      ),
    );
    const open = openPopEl();
    if (open?.classList.contains("slash")) open.replaceChildren(list);
    else {
      const c = v.coordsAtPos(s.from);
      const at = c ? new DOMRect(c.left, c.top, 0, c.bottom - c.top) : undefined;
      const el = openPop(host, list, t("admin.editor.blocks"), { ...(at ? { at } : {}), cls: "slash", keepFocus: true });
      el?.addEventListener("mousedown", (e) => e.preventDefault());
      el?.addEventListener("click", (e) => {
        const i = (e.target as Element).closest<HTMLElement>("[data-i]")?.dataset["i"];
        if (i !== undefined && slash) {
          slash.sel = Number(i);
          runSlash();
        }
      });
    }
    openPopEl()?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  };
  const runSlash = () => {
    if (!slash) return;
    const v = view();
    const b = slash.items[slash.sel];
    const from = slash.from;
    const to = v.state.selection.main.head;
    closeSlash();
    b?.run(v, from, to);
  };
  return {
    active: () => slash !== undefined,
    move(d) {
      if (!slash) return false;
      slash.sel = (slash.sel + d + slash.items.length) % slash.items.length;
      drawSlash();
      return true;
    },
    run() {
      if (!slash) return false;
      runSlash();
      return true;
    },
    close: closeSlash,
    update(u, typed) {
      // "/" typed at the start of a line or after a space opens the block menu.
      const head = u.state.selection.main.head;
      const line = u.state.doc.lineAt(head);
      const m = /(^|\s)\/([^\s/]{0,16})$/.exec(line.text.slice(0, head - line.from));
      if (!slash && m && typed) slash = { from: head - (m[2]?.length ?? 0) - 1, sel: 0, items: [] };
      if (slash) {
        const s = slash;
        if (head <= s.from || u.state.sliceDoc(s.from, s.from + 1) !== "/" || /\s/.test(u.state.sliceDoc(s.from + 1, head))) closeSlash();
        else drawSlash();
      }
    },
  };
}
