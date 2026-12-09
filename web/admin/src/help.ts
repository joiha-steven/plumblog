import { h } from "./dom";
import { icon } from "./icons";
import { t } from "./i18n";

/** Where the guides live: the repo's `guides/` folder on GitHub (the Worker serves no docs pages). */
export const GUIDES = "https://github.com/joiha-steven/plumblog/blob/main/guides/";

/** An option's help: one or two sentences, and the guide (a file in `guides/`, without `.md`) that says more. */
export interface Help {
  text: string;
  guide?: string;
}

/**
 * The "?" beside an option's label and the explanation it opens. The caller puts `btn` next to the label and
 * `panel` under the option's own hint; the panel is in the flow, so nothing beside the button moves when it opens.
 * Escape closes it and gives the focus back to the button.
 */
export function helpPair(id: string, label: string, help: Help): { btn: HTMLButtonElement; panel: HTMLElement } {
  const panelId = `${id}-help`;
  const btn = h("button", { class: "ib sm help-btn", type: "button", id: `${id}-help-btn`, "aria-expanded": "false", "aria-controls": panelId, "aria-label": t("admin.settings.help_for", { label }) }, icon("help"));
  const more = help.guide ? h("a", { href: `${GUIDES}${help.guide}.md`, target: "_blank", rel: "noopener" }, t("admin.settings.help_more")) : null;
  // `a command` in the text reads as code, as in a hint.
  const text = help.text.split("`").map((p, i) => (i % 2 ? h("code", {}, p) : p)).filter((p) => p !== "");
  const panel = h("div", { class: "help-panel", id: panelId, hidden: true }, h("p", {}, ...text), more);
  const set = (open: boolean): void => {
    panel.hidden = !open;
    btn.setAttribute("aria-expanded", String(open));
  };
  btn.addEventListener("click", () => set(panel.hidden === true));
  const escape = (e: KeyboardEvent): void => {
    if (e.key !== "Escape" || panel.hidden) return;
    e.stopPropagation();
    set(false);
    btn.focus();
  };
  btn.addEventListener("keydown", escape);
  panel.addEventListener("keydown", escape);
  return { btn, panel };
}

/** A label's row: the label and its "?". */
export const labelRow = (label: HTMLElement, btn: HTMLElement): HTMLElement => h("div", { class: "lab" }, label, btn);
