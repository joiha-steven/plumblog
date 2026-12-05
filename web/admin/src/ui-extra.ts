/** The part of the toast and the popover that only matters once one is on screen (loaded after the first paint: ui.ts `loadExtra`). */

import { h } from "./dom";
import { icon } from "./icons";
import { t } from "./i18n";
import type { Route } from "./router";
import type { ToastOptions } from "./ui";

/** The one polite live region, made as this part loads (before any toast is shown) and never removed: a region that is new in the page is often missed by screen readers. */
const liveRegion = (): HTMLElement => document.getElementById("live") ?? document.body.appendChild(h("div", { id: "live", class: "sr", role: "status", "aria-live": "polite", "aria-atomic": "true" }));
liveRegion();
/** When the region was made: the first text waits until it has existed for a frame and ~100 ms (a region inserted together with its text is often skipped). */
const bornAt = Date.now();

let toastTimer: ReturnType<typeof setTimeout> | undefined;
let announce: ReturnType<typeof setTimeout> | undefined;
let lastReach: ((e: KeyboardEvent) => void) | undefined;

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

/** The toast on screen, and the plain one that came while an action toast (Undo) was up: it waits and is shown when that one ends, so Undo is never replaced. */
let cur: { el: HTMLElement; act: boolean } | undefined;
let waiting: Parameters<typeof toast> | undefined;

/**
 * The toast itself: its text goes to the live region, the note stays while hovered or focused, one with a link
 * stays until closed, and one with a button (Undo) until closed or, with `ms`, until that time has passed.
 */
export function toast(text: string, a?: number | ToastOptions, link?: { text: string; href: string }): void {
  const o: ToastOptions = typeof a === "object" ? a : { ...(a !== undefined && { ms: a }), ...(link && { link }) };
  const ms = o.ms ?? 2600;
  // What a screen reader hears: with a button, it says so and how to reach it.
  const said = o.action ? t("admin.state.toast_action", { text, action: o.action.label }) : text;
  const rich = o.link !== undefined || o.action !== undefined;
  const sticky = o.link !== undefined || (o.action !== undefined && o.ms === undefined);
  if (cur?.act && !cur.el.isConnected) cur = undefined;
  if (cur?.act && !o.action) {
    waiting = [text, a, link];
    return;
  }
  waiting = undefined;
  document.querySelector(".toast")?.remove();
  clearTimeout(toastTimer);
  if (lastReach) document.removeEventListener("keydown", lastReach, true);
  const el = h("div", { class: "toast" }, text);
  // Where the keyboard was before the toast took it: closing the toast from inside gives it back.
  let back: HTMLElement | null = null;
  const close = (): void => {
    clearTimeout(toastTimer);
    document.removeEventListener("keydown", reach, true);
    const held = el.contains(document.activeElement);
    el.remove();
    if (held && back?.isConnected) back.focus();
    if (cur?.el !== el) return;
    cur = undefined;
    const w = waiting;
    waiting = undefined;
    if (w) toast(...w);
  };
  // The keyboard path to a toast's button without Tabbing through the page: Alt+Shift+T (the physical T key).
  const reach = (e: KeyboardEvent): void => {
    if (e.altKey && e.shiftKey && e.code === "KeyT") {
      e.preventDefault();
      el.querySelector<HTMLElement>(".toast-act, a, .toast-x")?.focus();
    }
  };
  if (rich) {
    lastReach = reach;
    document.addEventListener("keydown", reach, true);
  }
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
  cur = { el, act: o.action !== undefined };
  document.body.append(el);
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
      return t("admin.nav.manage_series");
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

