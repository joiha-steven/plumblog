/** The part of the toast and the popover that only matters once one is on screen (loaded after the first paint: ui.ts `loadExtra`). */

import { h } from "./dom";
import { icon } from "./icons";
import { loadArea, t } from "./i18n";
import { type Route, current, isAuth } from "./router";
import { type ToastOptions, expanded } from "./ui";

/** The one polite live region, made as this part loads (before any toast is shown) and never removed: a region that is new in the page is often missed by screen readers. */
const liveRegion = (): HTMLElement => document.getElementById("live") ?? document.body.appendChild(h("div", { id: "live", class: "sr", role: "status", "aria-live": "polite", "aria-atomic": "true" }));
liveRegion();
/** When the region was made: the first text waits until it has existed for a frame and ~100 ms (a region inserted together with its text is often skipped). */
const bornAt = Date.now();

let announce: ReturnType<typeof setTimeout> | undefined;

/** The group of buttons an inline question takes the place of (the CSS hides the sibling after it). */
const actionRow = (anchor: HTMLElement): HTMLElement => anchor.closest<HTMLElement>(".wh-act, .wh-fix, .row-act, .btn-row, .acts") ?? anchor;

/** An inline question (ui.ts `openPop`): stands before the anchor's row of actions (a lone button: after its row) and hides what it replaces, which `closePop` shows again; focus skips the destructive button. */
export function inline(anchor: HTMLElement, content: HTMLElement, label: string): HTMLElement {
  content.className += " inline";
  content.setAttribute("role", "group");
  content.setAttribute("aria-label", label);
  const at = actionRow(anchor);
  if (at === anchor) anchor.parentElement?.after(content);
  else at.before(content);
  at.hidden = true;
  expanded(anchor, true);
  content.querySelector<HTMLElement>("input,select,textarea,.btn:not(.danger):not(.primary)")?.focus();
  return at;
}

/** A popover: Tab past its last control (or Shift+Tab before its first) closes it and puts the keyboard back on its button, rather than dropping it into the page behind. */
export function popTab(e: KeyboardEvent, el: HTMLElement, close: () => void): void {
  const all = [...el.querySelectorAll<HTMLElement>("input, button, a[href], select, textarea, [tabindex]")].filter((x) => x.tabIndex >= 0 && !x.hasAttribute("disabled"));
  const edge = e.shiftKey ? all[0] : all.at(-1);
  if (!edge || document.activeElement === edge) {
    e.preventDefault();
    close();
  }
}

/** Focus that moves on out of the popover and its button (a pointer click is handled by `outside`) closes it. */
export function popFocusOut(el: HTMLElement, anchor: HTMLElement, current: () => boolean, close: () => void): void {
  el.addEventListener("focusout", (e) => {
    const to = e.relatedTarget;
    if (current() && to instanceof Node && !el.contains(to) && !anchor.contains(to)) close();
  });
}

/**
 * Toasts stand in one labelled landmark (axe `region`: content outside every landmark is missed by landmark
 * navigation). Made with the first toast and removed with the last, so no empty landmark is listed between them.
 */
const toastBox = (): HTMLElement => document.getElementById("toasts") ?? document.body.appendChild(h("aside", { id: "toasts", "aria-label": t("admin.state.toasts") }));

/** How each toast on screen is taken down (timer, key listener, the node), so a newer one can replace it. */
const closers = new Map<HTMLElement, () => void>();

/**
 * The toast itself: its text goes to the live region, the note stays while hovered or focused, one with a link
 * stays until closed, and one with a button (Undo) until closed or, with `ms`, until that time has passed. A toast
 * that comes while an Undo one is up (an error, say) shows at once above it: Undo is never replaced, nothing is held back.
 */
export function toast(text: string, a?: number | ToastOptions, link?: { text: string; href: string }): void {
  const o: ToastOptions = typeof a === "object" ? a : { ...(a !== undefined && { ms: a }), ...(link && { link }) };
  const ms = o.ms ?? 2600;
  // What a screen reader hears: with a button, it says so and how to reach it.
  const said = o.action ? t("admin.state.toast_action", { text, action: o.action.label }) : text;
  const rich = o.link !== undefined || o.action !== undefined;
  const sticky = o.link !== undefined || (o.action !== undefined && o.ms === undefined);
  // An Undo toast replaces everything; any other replaces the other plain ones and stands above an Undo.
  for (const [x, close] of closers) if (o.action || !x.querySelector(".toast-act")) close();
  const under = document.querySelector<HTMLElement>(".toast");
  let toastTimer: ReturnType<typeof setTimeout> | undefined;
  const el = h("div", { class: "toast" }, text);
  // Where the keyboard was before the toast took it: closing the toast from inside gives it back.
  let back: HTMLElement | null = null;
  const close = (): void => {
    clearTimeout(toastTimer);
    document.removeEventListener("keydown", reach, true);
    const held = el.contains(document.activeElement);
    const box = el.parentElement;
    el.remove();
    if (box?.id === "toasts" && !box.firstElementChild) box.remove();
    closers.delete(el);
    if (held && back?.isConnected) back.focus();
    // The Undo toast is gone: what stood above it drops to the bottom.
    if (el.querySelector(".toast-act")) for (const x of closers.keys()) x.style.removeProperty("--toast-lift");
  };
  closers.set(el, close);
  // The keyboard path to a toast's button without Tabbing through the page: Alt+Shift+T (the physical T key).
  const reach = (e: KeyboardEvent): void => {
    if (e.altKey && e.shiftKey && e.code === "KeyT") {
      e.preventDefault();
      el.querySelector<HTMLElement>(".toast-act, a, .toast-x")?.focus();
    }
  };
  if (rich) document.addEventListener("keydown", reach, true);
  if (o.link) el.append(h("a", { href: o.link.href, target: "_blank", rel: "noopener" }, o.link.text));
  const act = o.action;
  if (act) el.append(h("button", { type: "button", class: "toast-act", onclick: () => (close(), act.run()) }, act.label));
  if (rich) {
    el.append(h("button", { type: "button", class: "toast-x", "aria-label": t("admin.state.close"), title: t("admin.state.close"), onclick: close }, icon("close")));
    el.addEventListener("keydown", (e) => e.key === "Escape" && close());
  }
  const arm = (): void => {
    clearTimeout(toastTimer);
    if (!sticky) toastTimer = setTimeout(close, ms);
  };
  // Held while the pointer is on it or the keyboard is inside it.
  el.addEventListener("pointerenter", () => clearTimeout(toastTimer));
  el.addEventListener("pointerleave", () => !el.contains(document.activeElement) && arm());
  el.addEventListener("focusin", (e) => {
    clearTimeout(toastTimer);
    if (e.relatedTarget instanceof HTMLElement && !el.contains(e.relatedTarget)) back = e.relatedTarget;
  });
  el.addEventListener("focusout", (e) => !(e.relatedTarget instanceof Node && el.contains(e.relatedTarget)) && arm());
  // A toast rises above a showing tray by --tray-h, which the tray's ResizeObserver sets only after layout: a tray that
  // grew (or appeared) in this same task would place the toast one frame low, then jump it. Measured now, it lands once.
  const tray = document.querySelector<HTMLElement>(".tray:not([hidden])");
  if (tray) document.documentElement.style.setProperty("--tray-h", `${tray.offsetHeight}px`);
  if (under && !o.action) el.style.setProperty("--toast-lift", `${under.offsetHeight + 8}px`);
  toastBox().append(el);
  if (o.focus) el.querySelector<HTMLElement>(".toast-act")?.focus();
  arm();
  // Emptied, then filled a moment later: the same text twice in a row is still announced.
  const live = liveRegion();
  live.textContent = "";
  clearTimeout(announce);
  announce = setTimeout(() => (live.textContent = said), Math.max(50, 120 - (Date.now() - bornAt)));
}

/** The screen's own name for headers and the browser tab. */
export function screenName(route: Route): string {
  switch (route.screen) {
    case "posts":
      return t("admin.nav.posts");
    case "pages":
      return t("admin.nav.pages");
    case "media":
      return t("admin.nav.media");
    case "comments":
      return t("admin.nav.comments");
    case "tags":
      return t("admin.nav.tags");
    case "series":
      return t("admin.nav.series");
    case "account":
      return t("admin.account.title");
    case "new":
      return t("admin.nav.editor_new");
    case "edit":
      return t("admin.nav.editor_edit");
    // Every settings section, the log included: the section names load with the settings area, not the shell.
    case "syslog":
    case "settings":
      return t("admin.nav.settings");
    default:
      return t("admin.state.not_found_title");
  }
}

/** The browser tab's title: "<Screen> - <Site>" (an en dash). */
export function pageTitle(route: Route, site: string): string {
  return site ? `${screenName(route)} \u2013 ${site}` : screenName(route);
}

// iOS Safari in a tab (`navigator.standalone` is false only there): the one-time Home Screen card. It decides for itself in
// its own chunk, which is asked for here, so the shell carries nothing for it. Not on the sign-in pages.
if ((navigator as { standalone?: unknown }).standalone === false && !isAuth(current().screen)) {
  void Promise.all([import("./install-hint"), loadArea("install")]).then(([m]) => m.maybeShow());
}
