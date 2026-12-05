/** The part of the toast and the popover that only matters once one is on screen (loaded after the first paint: ui.ts `loadExtra`). */

import { h } from "./dom";
import { icon } from "./icons";
import { t } from "./i18n";
import { type ToastOptions, liveRegion } from "./ui";

let toastTimer: ReturnType<typeof setTimeout> | undefined;
let announce: ReturnType<typeof setTimeout> | undefined;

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

/** The toast itself: its text goes to the live region, the note stays while hovered or focused, and one with a link or a button stays until closed. */
export function toast(text: string, a?: number | ToastOptions, link?: { text: string; href: string }): void {
  const o: ToastOptions = typeof a === "object" ? a : { ...(a !== undefined && { ms: a }), ...(link && { link }) };
  const ms = o.ms ?? 2600;
  const sticky = o.link !== undefined || o.action !== undefined;
  document.querySelector(".toast")?.remove();
  clearTimeout(toastTimer);
  const el = h("div", { class: "toast" }, text);
  const close = (): void => {
    clearTimeout(toastTimer);
    el.remove();
  };
  if (o.link) el.append(h("a", { href: o.link.href, target: "_blank", rel: "noopener" }, o.link.text));
  const act = o.action;
  if (act) el.append(h("button", { type: "button", class: "toast-act", onclick: () => (close(), act.run()) }, act.label));
  if (sticky) {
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
  el.addEventListener("focusin", () => clearTimeout(toastTimer));
  el.addEventListener("focusout", (e) => !(e.relatedTarget instanceof Node && el.contains(e.relatedTarget)) && arm());
  // A toast rises above a showing tray by --tray-h, which the tray's ResizeObserver sets only after layout: a tray that
  // grew (or appeared) in this same task would place the toast one frame low, then jump it. Measured now, it lands once.
  const tray = document.querySelector<HTMLElement>(".tray:not([hidden])");
  if (tray) document.documentElement.style.setProperty("--tray-h", `${tray.offsetHeight}px`);
  document.body.append(el);
  arm();
  // Emptied, then filled a moment later: the same text twice in a row is still announced.
  const live = liveRegion();
  live.textContent = "";
  clearTimeout(announce);
  announce = setTimeout(() => (live.textContent = text), 50);
}

