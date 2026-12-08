/**
 * Two or more tabs over their panels, drawn as the segmented control (components.css `.seg`).
 * The open tab is `?tab=<key>` (absent for the first), so a refresh keeps it. It replaces the
 * history entry instead of adding one: Back makes the router redraw the screen (popstate), which
 * would drop unsaved edits in a form without a word, as a single-page app gets no beforeunload. Every panel is filled when the tabs are drawn
 * (a panel's `fill` may put its content off, with a placeholder meanwhile) and none is rebuilt on a switch, so
 * unsaved edits in a hidden form survive it.
 */

import { h } from "../dom";

export interface Tab {
  key: string;
  label: string;
  fill: (panel: HTMLElement) => void;
}

/** The tab in the URL, or the first when it names none of `keys`. */
export const tabFromUrl = (keys: readonly string[]): string => {
  const want = new URLSearchParams(location.search).get("tab");
  return want !== null && keys.includes(want) ? want : (keys[0] ?? "");
};

/** Puts the tab bar at the end of the section heading `top` (replacing one a previous draw left) and returns the panels, to go below it. */
export function tabs(top: HTMLElement, label: string, prefix: string, list: Tab[]): HTMLElement[] {
  const keys = list.map((x) => x.key);
  const panels = list.map((x) => {
    // Focusable (WAI-ARIA tabs): a panel may start with nothing to tab to, like the theme list.
    const p = h("div", { role: "tabpanel", id: `${prefix}-p-${x.key}`, "aria-labelledby": `${prefix}-t-${x.key}`, tabindex: 0 });
    p.hidden = true;
    return p;
  });
  const buttons = list.map((x, i) =>
    h(
      "button",
      { type: "button", role: "tab", id: `${prefix}-t-${x.key}`, "aria-controls": `${prefix}-p-${x.key}`, onclick: () => open(i, true) },
      x.label,
    ),
  );
  const open = (i: number, push: boolean): void => {
    const tab = list[i];
    if (!tab) return;
    buttons.forEach((b, j) => {
      b.setAttribute("aria-selected", String(j === i));
      b.tabIndex = j === i ? 0 : -1;
    });
    panels.forEach((p, j) => (p.hidden = j !== i));
    if (push) {
      const q = new URLSearchParams(location.search);
      if (i === 0) q.delete("tab");
      else q.set("tab", tab.key);
      const s = q.toString();
      const url = location.pathname + (s ? `?${s}` : "");
      if (url !== location.pathname + location.search) history.replaceState(history.state, "", url);
    }
  };
  // Arrow keys, Home and End move between tabs and open the one reached (WAI-ARIA tabs, automatic activation).
  const bar = h("div", { class: "seg", role: "tablist", "aria-label": label }, ...buttons);
  bar.addEventListener("keydown", (e) => {
    const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (at < 0) return;
    const n = buttons.length;
    const to = e.key === "ArrowRight" ? (at + 1) % n : e.key === "ArrowLeft" ? (at - 1 + n) % n : e.key === "Home" ? 0 : e.key === "End" ? n - 1 : -1;
    if (to < 0) return;
    e.preventDefault();
    buttons[to]?.focus();
    open(to, true);
  });
  list.forEach((x, i) => {
    const p = panels[i];
    if (p) x.fill(p);
  });
  open(Math.max(0, keys.indexOf(tabFromUrl(keys))), false);
  top.querySelector("[role=tablist]")?.remove();
  top.append(bar);
  return panels;
}
