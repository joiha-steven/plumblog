/** The editor's toolbar: the tool list, its buttons, the menus behind them, and what each tool does. Split out of index.ts. */

import { redo, undo } from "@codemirror/commands";
import type { EditorView } from "@codemirror/view";
import { type Child, h } from "../dom";
import { type IconName, icon } from "../icons";
import { t } from "../i18n";
import { closePop, openPop } from "../ui";
import { BLOCKS, picker } from "./blocks";
import { HIGHLIGHTS, heading, highlight, highlightAt, linePrefixes, ring, wrap } from "./commands";
import { shortcutOf, withKey } from "./keys";
import { roving } from "./roving";
import { openSheet } from "./sheet";

/** Where a tool sits: every width, not on phones, only from 760 px, or only in "More". */
type Show = "all" | "wide" | "mid" | "menu";
interface Tool {
  id: string;
  icon: IconName;
  show: Show;
}
const TOOLS: Tool[][] = [
  [{ id: "heading", icon: "heading", show: "all" }],
  [
    { id: "bold", icon: "bold", show: "all" },
    { id: "italic", icon: "italic", show: "all" },
    { id: "highlight", icon: "highlight", show: "mid" },
    // Highlight takes strikethrough's place so the bar keeps its width; strikethrough stays in
    // the selection bubble and, with underline, in "More".
    { id: "underline", icon: "underline", show: "menu" },
    { id: "ring", icon: "ring", show: "menu" },
    { id: "ring_red", icon: "ring", show: "menu" },
    { id: "strike", icon: "strike", show: "menu" },
    { id: "code", icon: "code", show: "mid" },
  ],
  [
    { id: "link", icon: "link", show: "all" },
    { id: "quote", icon: "quote", show: "mid" },
    { id: "picture", icon: "image", show: "all" },
  ],
  [
    { id: "list", icon: "ul", show: "wide" },
    { id: "numbered", icon: "ol", show: "mid" },
    { id: "task", icon: "task", show: "mid" },
  ],
  [
    { id: "table", icon: "table", show: "wide" },
    { id: "math", icon: "math", show: "menu" },
    { id: "footnote", icon: "footnote", show: "menu" },
    { id: "divider", icon: "hr", show: "menu" },
  ],
  [
    { id: "undo", icon: "undo", show: "wide" },
    { id: "redo", icon: "redo", show: "wide" },
  ],
];
const SHOW_CLASS: Record<Show, string> = { all: "", wide: " wide-only", mid: " wide-only mid", menu: " menu-only" };

export const toolName = (id: string): string =>
  // i18n: admin.editor.tool.heading admin.editor.tool.bold admin.editor.tool.italic admin.editor.tool.strike admin.editor.tool.code admin.editor.tool.link admin.editor.tool.quote admin.editor.tool.picture admin.editor.tool.list admin.editor.tool.numbered admin.editor.tool.task admin.editor.tool.table admin.editor.tool.math admin.editor.tool.footnote admin.editor.tool.divider admin.editor.tool.undo admin.editor.tool.redo admin.editor.tool.highlight admin.editor.tool.underline admin.editor.tool.ring admin.editor.tool.ring_red
  t(`admin.editor.tool.${id}`);

/** A menu row's shortcut, right-aligned and quiet, or nothing when it has none. */
const kbd = (id: string): HTMLElement | null => {
  const k = shortcutOf(id);
  return k ? h("span", { class: "k" }, k) : null;
};

const toolButton = (x: Tool): HTMLElement => {
  const name = withKey(toolName(x.id), x.id);
  if (x.id === "highlight") {
    return h(
      "button",
      { class: `ib${SHOW_CLASS[x.show]}`, type: "button", "data-tool": x.id, "aria-haspopup": "menu", "aria-expanded": "false", "aria-label": toolName(x.id), title: name },
      icon(x.icon),
    );
  }
  if (x.id === "heading") {
    return h(
      "button",
      { class: "ib tx", type: "button", "data-tool": x.id, "aria-haspopup": "menu", "aria-expanded": "false", "aria-label": toolName(x.id), title: name },
      icon("heading"),
      icon("chev"),
    );
  }
  return h(
    "button",
    { class: `ib${SHOW_CLASS[x.show]}`, type: "button", "data-tool": x.id, "aria-label": toolName(x.id), title: name },
    icon(x.icon),
  );
};

/** Fills the toolbar with its buttons; `run` is called with the tool and the button pressed. */
function drawToolbar(toolbar: HTMLElement, run: (id: string, btn: HTMLElement) => void): void {
  const groups: Child[] = [];
  TOOLS.forEach((g, i) => {
    if (i) groups.push(h("span", { class: "sep", "aria-hidden": "true" }));
    groups.push(...g.map(toolButton));
  });
  groups.push(
    h("span", { class: "sep", "aria-hidden": "true" }),
    h(
      "button",
      { class: "ib", type: "button", "data-tool": "more", "aria-haspopup": "menu", "aria-expanded": "false", "aria-label": t("admin.editor.more_tools"), title: t("admin.editor.more_tools") },
      icon("more"),
    ),
  );
  for (const g of groups) if (g instanceof Node) toolbar.append(g);
  roving(toolbar);
  // Keep the text selection when a tool is pressed.
  toolbar.addEventListener("mousedown", (e) => {
    if ((e.target as Element).closest(".ib")) e.preventDefault();
  });
  toolbar.addEventListener("click", (e) => {
    const b = (e.target as Element).closest<HTMLElement>("[data-tool]");
    if (b?.dataset["tool"]) run(b.dataset["tool"], b);
  });
}

/** Focus and typewriter mode: read by the keys and the "More" menu, set by the tools. */
export interface Flags {
  focus: boolean;
  typewriter: boolean;
}

export interface ToolsCtx {
  view: () => EditorView;
  /** The editor's root: focus mode is a class on it, and the screen-reader notice sits in it. */
  root: HTMLElement;
  toolbar: HTMLElement;
  flags: Flags;
  phone: () => boolean;
  /** Opens the link prompt (bubble.ts). */
  linkPrompt: (v: EditorView, anchor?: HTMLElement) => void;
  /** Hides the selection bubble for a popover opened from the bar (bubble.ts). */
  dropBubble: (anchor: Element) => { onClose?: () => void };
}

export interface Tools {
  runTool(id: string, btn?: HTMLElement): void;
  toggleFocus(): void;
}

const headingMenu = (c: ToolsCtx, btn: HTMLElement): void => {
  const levels: [number, string, string, string][] = [
    [0, "\u00b6", t("admin.editor.heading.paragraph"), "paragraph"],
    [1, "H1", t("admin.editor.heading.h1"), "h1"],
    [2, "H2", t("admin.editor.heading.h2"), "h2"],
    [3, "H3", t("admin.editor.heading.h3"), "h3"],
    [4, "H4", t("admin.editor.heading.h4"), "h4"],
  ];
  const menu = h(
    "div",
    { role: "menu" },
    ...levels.map(([n, mark, label, id]) =>
      h(
        "button",
        { class: "menu-item", type: "button", role: "menuitem", onclick: () => (closePop(false), heading(c.view(), n)) },
        h("span", { class: "ico" }, mark),
        h("span", {}, label),
        kbd(id),
      ),
    ),
  );
  menu.addEventListener("mousedown", (e) => e.preventDefault());
  openPop(btn, menu, toolName("heading"), { below: true, ...c.dropBubble(btn) });
};

const highlightMenu = (c: ToolsCtx, btn: HTMLElement): void => {
  const view = c.view();
  // The color already on the selection shows as selected; picking it again removes it.
  const current = highlightAt(view);
  const pots = h(
    "div",
    { class: "pots", role: "menu", "aria-label": toolName("highlight") },
    ...HIGHLIGHTS.map((col) => {
      // i18n: admin.editor.color.yellow admin.editor.color.green admin.editor.color.pink admin.editor.color.orange admin.editor.color.blue
      const name = t(`admin.editor.color.${col}`);
      const pot = h("button", {
        class: "pot",
        type: "button",
        role: "menuitemradio",
        "aria-checked": String(col === current),
        "aria-label": name,
        title: name,
        onclick: () => (closePop(false), highlight(view, col)),
      });
      pot.style.setProperty("--pot-color", `var(--hl-${col})`);
      return pot;
    }),
  );
  pots.addEventListener("mousedown", (e) => e.preventDefault());
  // A pointer leaves focus in the text (keys and menus never take it): it stays there, so no
  // focus ring shows on a pot nobody tabbed to. From the keyboard, focus moves to the pots.
  openPop(btn, pots, toolName("highlight"), { below: true, cls: "pop-pots", keepFocus: view.hasFocus, ...c.dropBubble(btn) });
};

export function createTools(c: ToolsCtx): Tools {
  /** Routine notices (a mode turned on or off) are for screen readers only; a toast is for errors. */
  const status = h("span", { class: "sr", role: "status" });
  c.root.append(status);
  const say = (text: string) => {
    status.textContent = "";
    requestAnimationFrame(() => (status.textContent = text));
  };
  const toggleFocus = () => {
    c.flags.focus = !c.flags.focus;
    c.root.classList.toggle("focus", c.flags.focus);
    say(c.flags.focus ? t("admin.editor.focus_on") : t("admin.editor.focus_off"));
    c.view().focus();
  };
  const block = (id: string) => {
    const view = c.view();
    const head = view.state.selection.main.head;
    BLOCKS.find((b) => b.id === id)?.run(view, head, head);
  };
  const moreMenu = (btn: HTMLElement) => {
    const hidden = TOOLS.flat().filter((x) => x.id !== "heading" && !c.toolbar.querySelector<HTMLElement>(`[data-tool="${x.id}"]`)?.offsetParent);
    const toggle = (id: "focus" | "typewriter", on: boolean, ic: IconName, label: string) =>
      h(
        "button",
        { class: "menu-item", type: "button", role: "menuitemcheckbox", "aria-checked": String(on), "data-tool": id },
        icon(ic),
        h("span", {}, label),
        on ? h("span", { class: "k" }, icon("check")) : kbd(id),
      );
    const menu = h(
      "div",
      { role: "menu", "aria-label": t("admin.editor.more_tools") },
      ...hidden.map((x) =>
        h(
          "button",
          { class: "menu-item", type: "button", role: "menuitem", "data-tool": x.id },
          icon(x.icon),
          h("span", {}, toolName(x.id)),
          kbd(x.id),
        ),
      ),
      hidden.length ? h("div", { class: "menu-sep" }) : null,
      toggle("focus", c.flags.focus, "focus", t("admin.editor.focus")),
      toggle("typewriter", c.flags.typewriter, "type", t("admin.editor.typewriter")),
      h("div", { class: "menu-sep" }),
      h("button", { class: "menu-item", type: "button", role: "menuitem", "data-tool": "sheet" }, icon("keyboard"), h("span", {}, t("admin.editor.keys.title")), kbd("sheet")),
    );
    menu.addEventListener("mousedown", (e) => e.preventDefault());
    menu.addEventListener("click", (e) => {
      const id = (e.target as Element).closest<HTMLElement>("[data-tool]")?.dataset["tool"];
      if (!id) return;
      closePop(false);
      runTool(id, btn);
    });
    openPop(btn, menu, t("admin.editor.more_tools"), { below: !c.phone(), ...c.dropBubble(btn) });
  };
  const runTool = (id: string, btn?: HTMLElement) => {
    const view = c.view();
    const actions: Record<string, () => void> = {
      heading: () => btn && headingMenu(c, btn),
      bold: () => wrap(view, "**"),
      italic: () => wrap(view, "*"),
      strike: () => wrap(view, "~~"),
      highlight: () => (btn ? highlightMenu(c, btn) : highlight(view, HIGHLIGHTS[0])),
      underline: () => wrap(view, "++"),
      ring: () => ring(view, "ink"),
      ring_red: () => ring(view, "red"),
      code: () => wrap(view, "`"),
      link: () => c.linkPrompt(view, btn),
      picture: () => picker.open(view.state.selection.main.head),
      quote: () => linePrefixes(view, "> "),
      list: () => linePrefixes(view, "- "),
      numbered: () => linePrefixes(view, "1. "),
      task: () => linePrefixes(view, "- [ ] "),
      table: () => block("table"),
      math: () => block("math"),
      footnote: () => block("footnote"),
      divider: () => block("divider"),
      undo: () => (undo(view), view.focus()),
      redo: () => (redo(view), view.focus()),
      more: () => btn && moreMenu(btn),
      focus: toggleFocus,
      sheet: openSheet,
      typewriter: () => {
        c.flags.typewriter = !c.flags.typewriter;
        say(c.flags.typewriter ? t("admin.editor.typewriter_on") : t("admin.editor.typewriter_off"));
        view.focus();
      },
    };
    actions[id]?.();
  };
  drawToolbar(c.toolbar, runTool);
  return { runTool, toggleFocus };
}
