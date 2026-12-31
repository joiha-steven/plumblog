/** Pieces the steps of the import share. */
import { h } from "../dom";
import { num, t } from "../i18n";
import { icon } from "../icons";
import { editHref } from "../router";
import { closePop, openPop } from "../ui";
import type { Line, Report, Section } from "./report";
import { groupHint, groupName } from "./words";

/** One step on the screen. `update` is called when the import moved on within the step. */
export interface View {
  el: HTMLElement;
  update: () => void;
  /** What a screen reader should hear now; it is told when this changes. */
  say?: () => string;
  /** The step is left. */
  gone?: () => void;
}

const PAGE = 50;

export const heading = (id: string, text: string): HTMLElement => h("h3", { class: "grp", id, tabindex: "-1" }, text);
export const section = (id: string, title: string, ...children: Parameters<typeof h>[2][]): HTMLElement => h("section", { class: "sec cols", "aria-labelledby": id }, heading(id, title), ...children);
export const hint = (text: string): HTMLElement => h("p", { class: "hint" }, text);
export const button = (text: string, press: (at: HTMLButtonElement) => void, cls = "btn"): HTMLButtonElement => {
  const b: HTMLButtonElement = h("button", { class: cls, type: "button", onclick: () => press(b) }, text);
  return b;
};

/** Asks in place of the button's row. */
export function ask(anchor: HTMLElement, title: string, text: string, yes: string, run: () => void): void {
  const cancel = button(t("admin.common.cancel"), () => closePop());
  const go = button(yes, () => (closePop(false), run()), "btn danger");
  openPop(anchor, h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, title), hint(text)), h("div", { class: "btn-row end" }, cancel, go)), title);
}
export const askOver = (anchor: HTMLElement, run: () => void): void => ask(anchor, t("admin.import.over_title"), t("admin.import.over_text"), t("admin.import.over"), run);

/** A hidden file input behind a button. */
export function fileButton(text: string, chosen: (file: File) => void, cls = "btn primary"): { button: HTMLButtonElement; input: HTMLInputElement } {
  const input = h("input", { type: "file", accept: ".xml,text/xml,application/xml", hidden: true });
  input.addEventListener("change", () => {
    const file = input.files?.[0];
    // So that the same file can be chosen twice in a row.
    input.value = "";
    if (file) chosen(file);
  });
  return { button: button(text, () => input.click(), cls), input };
}

/** A thin bar that fills from the start; `label` names it for a screen reader. */
export function bar(label: string): { el: HTMLElement; set: (share: number, text?: string) => void } {
  const fill = h("i", {});
  const el = h("div", { class: "imp-bar", role: "progressbar", "aria-label": label, "aria-valuemin": "0", "aria-valuemax": "100" }, fill);
  return {
    el,
    set: (part, text) => {
      el.setAttribute("aria-valuenow", String(Math.floor(part * 100)));
      if (text) el.setAttribute("aria-valuetext", text);
      // CSSOM, not a style attribute: the CSP blocks those.
      fill.style.transform = `scaleX(${part})`;
    },
  };
}

/** Titles come from the file: always as text. */
function row(line: Line): HTMLElement {
  const title = line.title || t("admin.posts.untitled");
  return h("li", { class: "imp-line" }, line.post === null ? h("span", {}, title) : h("a", { href: editHref(line.post) }, title), line.why ? h("span", { class: "hint" }, line.why) : null);
}

/** A group that opens; its posts are drawn when it does, some at a time. */
function group(s: Section): HTMLElement {
  const body = h("div", { class: "imp-body" });
  const total = s.lines.length + s.wide;
  const fill = (): void => {
    const list = h("ul", { class: "imp-lines" });
    const tail = h("div", {});
    let shown = 0;
    const more = (): void => {
      const next = s.lines.slice(shown, shown + PAGE).map(row);
      const again = shown > 0;
      shown += next.length;
      list.append(...next);
      tail.replaceChildren(...(shown < s.lines.length ? [button(t("admin.list.more"), more)] : s.wide && s.lines.length ? [hint(t("admin.import.wide", { count: s.wide }))] : []));
      if (!again) return;
      // The button may be gone: a keyboard goes on with the first new line.
      next[0]?.setAttribute("tabindex", "-1");
      next[0]?.focus();
    };
    body.replaceChildren(hint(groupHint(s.group, s.codes)), list, tail);
    more();
    if (!s.lines.length) list.remove();
  };
  const el = h("details", { class: "imp-grp" }, h("summary", {}, h("span", {}, groupName(s.group)), h("span", { class: "imp-n" }, num(total)), icon("chev")), body);
  el.addEventListener("toggle", () => {
    if (el.open && !body.firstChild) fill();
  });
  return el;
}

export function groups(r: Report): HTMLElement[] {
  return [...(r.sections.length ? [h("div", { class: "imp-grps" }, ...r.sections.map(group))] : []), ...(r.aside ? [hint(t("admin.import.aside", { count: r.aside }))] : [])];
}
