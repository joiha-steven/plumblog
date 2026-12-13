/** Shared pieces every screen composes (styles: web/admin/css/components.css). */

import type { ApiError } from "./api/client";
import { type Child, h } from "./dom";
import { type IconName, icon } from "./icons";
import { lang, t } from "./i18n";
import type { Route } from "./router";

/** Page header: title left, actions right (search, when a page has it, last). */
export function head(title: string, ...actions: Child[]): HTMLElement {
  // Focus lands on the title after a route change, so screen readers announce the page.
  return h("header", { class: "head" }, h("h1", { tabindex: -1 }, title), ...actions);
}

export function empty(o: {
  icon?: IconName;
  title: string;
  hint?: string;
  action?: Child;
  full?: boolean;
}): HTMLElement {
  return h(
    "div",
    { class: o.full ? "empty full" : "empty" },
    o.icon ? icon(o.icon) : null,
    h("strong", {}, o.title),
    o.hint ? h("span", {}, o.hint) : null,
    o.action ?? null,
  );
}

/** The text under a failed call: the daily database quota says when it resets (reader's time zone), anything else the generic hint with its code. */
export function errorHint(e: ApiError): string {
  const limit = limitText(e);
  if (limit !== undefined) return limit;
  // The reader gets plain words; the code stays findable in the console.
  console.error("admin: api error", e.code, e.status);
  return t("admin.state.error_hint");
}

/**
 * The demo site's refusal sentence, or a daily limit's message with its reset time (reader's time zone), or undefined for any other
 * error; screens put it after their own field and network branches. D1's quota on every screen;
 * the per-user write day (`api.daily_write_limit`) only where a screen passes its own wording
 * (`writeDay`, so its key stays in that screen's area, not the shell's).
 */
export function limitText(e: ApiError, writeDay?: (time: string) => string): string | undefined {
  if (e.code === "demo.read_only") return t("admin.state.demo_refused");
  if (e.resets_at === undefined) return undefined;
  const time = new Date(e.resets_at).toLocaleTimeString(lang(), { hour: "numeric", minute: "2-digit" });
  if (e.code === "store.daily_limit") return t("admin.state.daily_limit", { time });
  if (writeDay && e.code === "api.daily_write_limit") return writeDay(time);
  return undefined;
}

export function failed(err: ApiError, retry: () => void): HTMLElement {
  const network = err.code === "network";
  return h(
    "div",
    { role: "alert" },
    empty({
      icon: network ? "offline" : "alert",
      title: network ? t("admin.state.network_title") : t("admin.state.error_title"),
      hint: network ? t("admin.state.network_hint") : errorHint(err),
      action: h("button", { class: "btn", type: "button", onclick: retry }, t("admin.state.retry")),
      full: true,
    }),
  );
}

/** One console line for an error nobody sees on screen, in the shell so the editor frame (one TCP window) does not repeat the call's text. */
export const logError = (what: string, e: unknown): void => console.error(`admin: ${what}`, e);

/** A lazy chunk that did not load (offline, or a deploy renamed it). Logged; online, a retry reloads the page, since the old name is gone for good. */
export function chunkFailed(what: string, e: unknown, retry: () => void, offline: () => boolean): HTMLElement {
  logError(`${what} failed to load`, e);
  return failed({ code: "network", status: 0 }, offline() ? retry : () => location.reload());
}

/**
 * Keeps the heading settings.ts already drew (a new equal-size one drawn later would become the LCP)
 * or draws it with skeleton rows; `below` swaps everything under it.
 */
export function sectionTop(box: HTMLElement, title: string, ...lines: string[]): { top: HTMLElement; below: (...nodes: Node[]) => void } {
  const first = box.firstElementChild;
  const early = first instanceof HTMLElement && first.matches("header.sec") ? first : null;
  const top = early ?? secHeader(title, ...lines);
  if (!early) box.replaceChildren(top, loadingRows(3));
  return {
    top,
    below: (...nodes) => {
      while (top.nextSibling) top.nextSibling.remove();
      top.after(...nodes);
    },
  };
}

/** A section's heading and intro lines. Settings draws it before the section's own chunk has loaded. */
export const secHeader = (title: string, ...lines: string[]): HTMLElement =>
  h("header", { class: "sec" }, h("h2", {}, title), ...lines.map((l) => h("p", { class: "hint" }, l)));

/** Placeholder rows while a list loads; widths vary so it reads as text, not a grid. */
export function loadingRows(n = 5): HTMLElement {
  const widths = ["45%", "60%", "38%", "52%", "41%"];
  const rows = Array.from({ length: n }, (_, i) => {
    const title = h("div", { class: "skel" });
    title.style.width = widths[i % widths.length] ?? "50%";
    // The excerpt line runs the full row, so the placeholder fills the content width like the list it stands for.
    const line = h("div", { class: "skel sm" });
    return h("div", { class: "row", "aria-hidden": "true" }, h("div", { class: "row-main" }, title, line));
  });
  return h(
    "div",
    { class: "rows", "aria-busy": "true" },
    h("span", { class: "sr", role: "status" }, t("admin.state.loading")),
    ...rows,
  );
}

/**
 * A network change. The account page holds what a redraw would lose (an API token shown once), so
 * there only the offline banner (the main's first child) follows; any other screen redraws. The editor
 * is redrawn too: that is how a post created while the network was down opens as saved.
 */
export function followNetwork(main: HTMLElement | null, screen: string, offline: boolean, render: () => void): void {
  if (screen !== "account" || !main) return render();
  const banner = main.firstElementChild?.classList.contains("banner") ? main.firstElementChild : null;
  if (offline && !banner) main.prepend(offlineBanner());
  if (!offline) banner?.remove();
}

export function offlineBanner(): HTMLElement {
  return h(
    "div",
    { class: "banner", role: "status" },
    icon("offline"),
    h("div", {}, h("b", {}, t("admin.state.offline_title")), " ", t("admin.state.offline_hint")),
  );
}

/** The offline banner of a screen that cannot be redrawn (the editor): docked at the bottom, outside the page it must not disturb. */
export function offlineDock(on: boolean): void {
  const at = document.querySelector(".banner.dock");
  if (!on) at?.remove();
  else if (!at) document.body.append(Object.assign(offlineBanner(), { className: "banner dock" }));
}

/**
 * The open state, on a trigger only: a popover anchored on text (the editor's "/" menu, a picture) has no
 * control to carry it, and `aria-expanded` there is invalid ARIA (axe aria-allowed-attr, critical).
 */
export function expanded(anchor: Element, open: boolean): void {
  if (anchor.matches("button, [aria-haspopup]")) anchor.setAttribute("aria-expanded", String(open));
}

let pop: { el: HTMLElement; anchor: HTMLElement; onClose?: (() => void) | undefined; replaced?: HTMLElement } | undefined;

export function closePop(refocus = true): void {
  if (!pop) return;
  const { el, anchor, onClose, replaced } = pop;
  pop = undefined;
  el.remove();
  if (replaced) replaced.hidden = false;
  expanded(anchor, false);
  document.removeEventListener("pointerdown", outside, true);
  document.removeEventListener("keydown", onKey, true);
  if (refocus) anchor.focus();
  onClose?.();
}

function outside(e: Event): void {
  const target = e.target as Node;
  if (pop && !pop.el.contains(target) && !pop.anchor.contains(target)) closePop();
}

function onKey(e: KeyboardEvent): void {
  // A question whose row was redrawn has nothing to give focus back to; one with a write in flight (its buttons are disabled) stays, so the answer lands where it is read.
  if (e.key === "Escape" && !e.isComposing && e.keyCode !== 229 && !pop?.el.querySelector(":disabled")) {
    const live = pop?.el.isConnected;
    if (live) e.preventDefault();
    closePop(live);
  } else if (e.key === "Tab" && pop?.el.contains(document.activeElement)) {
    extra?.popTab(e, pop.el, closePop);
  }
}

/** A popover next to `anchor`: beside it on wide screens, above it on phones. */
export interface PopOptions {
  /** Where to place it instead of the anchor's own box (a text position, say). */
  at?: DOMRect;
  /** Extra class on the popover (`slash`). */
  cls?: string;
  /** Keep focus where it is (the "/" menu: the writer keeps typing). */
  keepFocus?: boolean;
  /** Below the anchor instead of beside it. */
  below?: boolean;
  /** Called once it has closed, however that happened. */
  onClose?: () => void;
  /**
   * Ask in the page instead of over it: the content stands in place of the anchor's
   * row of actions (else the anchor). A question (`.confirm`) is always asked this way, because a popover
   * above its button covers the row it is about on a phone. Cancel and Escape work as in a popover; Enter acts
   * on the focused button only (no global Enter key).
   */
  inline?: boolean;
}

export function openPop(anchor: HTMLElement, content: HTMLElement, label: string, o: PopOptions = {}): HTMLElement | undefined {
  // An inline question is placed by the lazy part (in memory a moment after the first paint). One asked before it has
  // arrived waits for it, since a popover covers the row it is about; if it cannot load, it is asked as a popover.
  const asks = o.inline ?? content.classList.contains("confirm");
  if (asks && !extra) {
    void loadExtra().then(() => {
      if (anchor.isConnected) openPop(anchor, content, label, { ...o, inline: extra !== undefined });
    });
    return content;
  }
  if (extra && asks) {
    closePop(false);
    pop = { ...o, el: content, anchor, replaced: extra.inline(anchor, content, label) };
    document.addEventListener("keydown", onKey, true);
    return content;
  }
  const reopen = pop?.anchor !== anchor || o.at !== undefined;
  closePop(!o.keepFocus);
  if (!reopen) return undefined;
  const el = h("div", { class: o.cls ? `pop ${o.cls}` : "pop", role: "dialog", "aria-label": label }, content);
  document.body.append(el);
  const r = o.at ?? anchor.getBoundingClientRect();
  const p = el.getBoundingClientRect();
  const vw = document.documentElement.clientWidth;
  const vh = window.innerHeight;
  const gap = 8;
  const edge = 16;
  let x: number;
  let y: number;
  if (o.below || o.at) {
    x = r.left;
    y = r.bottom + p.height + gap > vh ? r.top - p.height - gap : r.bottom + gap;
  } else if (vw >= 600) {
    x = r.right + gap;
    y = Math.min(r.bottom - p.height, vh - p.height - edge);
  } else {
    x = r.right - p.width;
    y = r.top - p.height - gap;
  }
  el.style.left = `${Math.max(edge, Math.min(x, vw - p.width - edge))}px`;
  el.style.top = `${Math.max(edge, y)}px`;
  expanded(anchor, true);
  pop = { ...o, el, anchor };
  // Focus went on to something else on purpose (a menu item opened a dialog): it stays there.
  extra?.popFocusOut(el, anchor, () => pop?.el === el, () => closePop(false));
  setTimeout(() => document.addEventListener("pointerdown", outside, true));
  document.addEventListener("keydown", onKey, true);
  if (!o.keepFocus) el.querySelector<HTMLElement>("input, button, a")?.focus();
  return el;
}

/** The open popover's element, if any. */
export const openPopEl = (): HTMLElement | undefined => pop?.el;

export interface ToastOptions {
  /** How long it stays when nothing holds it. */
  ms?: number;
  /** A page that opens in a new tab. */
  link?: { text: string; href: string };
  /** A button (Undo): `run` is called on press, then the toast goes. */
  action?: { label: string; run: () => void };
  /** Put the keyboard on the button once shown (a key started the action that made the toast). */
  focus?: boolean;
}

type Extra = typeof import("./ui-extra");
let extra: Extra | undefined;
let loading: Promise<void> | undefined;
let titled: [Route, string] | undefined;

/**
 * The browser tab's title per screen ("<Screen> - <Site>"): drawn once the lazy part is in; the page's own
 * <title> (the site's name) covers the first paint.
 */
export function setTitle(route: Route, site: string): void {
  if (extra) document.title = extra.pageTitle(route, site);
  else titled = [route, site];
}


/**
 * Runs `fn` after the page's first large paint (its LCP candidate): work that draws nothing the reader
 * is waiting for (language chips, the site's time zone, the comment count) stays out of the first load,
 * where each request it starts counts against Lighthouse's LCP (#229). When a paint was already reported
 * (a later screen) it runs at once; a browser that reports none runs it after one second.
 */
export function afterPaint(fn: () => void): void {
  let ran = false;
  const run = (): void => {
    if (ran) return;
    ran = true;
    // The entry is reported a little before its paint time counts: the pause keeps the work's requests behind it.
    setTimeout(fn, 150);
  };
  try {
    if (!PerformanceObserver.supportedEntryTypes.includes("largest-contentful-paint")) throw new Error("no LCP entries");
    const watch: PerformanceObserver = new PerformanceObserver(() => {
      watch.disconnect();
      run();
    });
    watch.observe({ type: "largest-contentful-paint", buffered: true });
    setTimeout(() => (watch.disconnect(), run()), 1000);
  } catch {
    // No observer (an old browser, the tests' DOM): nothing to wait for.
    ran = true;
    fn();
  }
}

/**
 * The parts only a toast or an open popover needs (hold, Undo, close, Tab handling) live in their own
 * chunk, asked for once the first screen has painted so it is not counted in the first load. A toast
 * or popover before it arrives waits for it (a failed load shows the text alone).
 */
export function loadExtra(): Promise<void> {
  return (loading ??= import("./ui-extra").then(
    (m) => {
      extra = m;
      if (titled) setTitle(...titled);
    },
    (e: unknown) => {
      loading = undefined;
      console.error("admin: the toast and popover part failed to load", e);
    },
  ));
}

/**
 * Toasts stand in one labelled landmark (axe `region`: content outside every landmark is missed by landmark
 * navigation). Made with the first toast and removed with the last, so no empty landmark is listed between them.
 */
export const toastBox = (): HTMLElement => document.getElementById("toasts") ?? document.body.appendChild(h("aside", { id: "toasts", "aria-label": t("admin.state.toasts") }));

/**
 * A short note at the bottom of the screen, read out through the live region; with a link or a button
 * (`toast(text, { action })`) it stays until closed. `toast(text, ms?, link?)` and `toast(text, options)` both work.
 */
export function toast(text: string, a?: number | ToastOptions, link?: { text: string; href: string }): void {
  if (extra) return extra.toast(text, a, link);
  void loadExtra().then(() => (extra ? extra.toast(text, a, link) : toastBox().append(h("div", { class: "toast", role: "status" }, text))));
}

/** A row's actions behind one "more" (three dots) button (tags, series, redirects): the same control on every list. */
export function rowMenu(label: string, items: readonly (readonly [string, (anchor: HTMLElement) => void])[]): HTMLButtonElement {
  const btn: HTMLButtonElement = h(
    "button",
    {
      class: "ib",
      type: "button",
      "aria-haspopup": "dialog",
      "aria-expanded": "false",
      "aria-label": label,
      title: label,
      // Below the button (above when there is no room), so the menu never covers it.
      onclick: () => openPop(btn, h("div", {}, ...items.map(([text, act]) => h("button", { class: "menu-item", type: "button", onclick: () => (closePop(false), act(btn)) }, text))), label, { below: true }),
    },
    icon("more"),
  );
  return btn;
}

/**
 * One installed theme or plugin: the human name and version, the description, then the id and author on a
 * meta line; `state` (an exceptional state only) and `extra` follow. An optional trailing control sits on the name line.
 */
export function extRow(o: { id: string; name: string; ident: string; version: string | null; description: string | null; author: string | null; state?: HTMLElement | null; extra?: HTMLElement | null; end?: Child }): HTMLElement {
  return h(
    "div",
    { class: "pk ext", role: "listitem" },
    h(
      "div",
      { class: "pk-main" },
      h("div", { class: "pk-name", id: o.id }, o.name, o.version ? h("span", { class: "ext-ver" }, o.version) : null),
      o.description ? h("p", { class: "ext-desc" }, o.description) : null,
      // The id is shown only when the name line is something else (a package with no title shows its id there).
      o.ident !== o.name || o.author ? h("div", { class: "pk-meta" }, o.ident !== o.name ? h("span", { class: "ext-id" }, o.ident) : null, o.author ? h("span", {}, t("admin.options.by", { author: o.author })) : null) : null,
      o.state ?? null,
      o.extra ?? null,
    ),
    o.end ? h("div", { class: "pk-end" }, o.end) : null,
  );
}

/** A sentence whose `{folder}`-style placeholders are shown as code (the commands are not translated). */
export function withCode(say: (args: Record<string, string>) => string, code: Record<string, string>): Child[] {
  const mark = (n: string): string => `\uE000${n}\uE001`;
  const text = say(Object.fromEntries(Object.keys(code).map((n) => [n, mark(n)])));
  return text.split(/\uE000|\uE001/).map((part, i) => (i % 2 ? h("code", {}, code[part] ?? part) : part));
}

/** A reader without the owner's permission gets a plain message, never a broken screen. */
export function forbidden(): HTMLElement {
  return empty({ icon: "lock", title: t("admin.state.no_permission_title"), hint: t("admin.state.no_permission_hint"), full: true });
}
