/**
 * The upload tray: a fixed box at the bottom of the screen that holds one row per file (or job)
 * in progress, so progress never pushes the page's own content around. It knows nothing about
 * what the rows are: the caller names them, sets their progress and ends them. The summary line
 * and each new message are announced (errors assertively, notes politely), each once; progress is not.
 */

import { h } from "./dom";
import { icon } from "./icons";
import { t } from "./i18n";

/** Finished rows stay while anything runs, then leave together after this long (or with the next Dismiss when a message stays). */
export const TRAY_DONE_MS = 3000;

export interface TraySummary {
  /** Rows that ended well, or with a note. */
  done: number;
  total: number;
  failed: number;
}

export interface TrayOptions {
  /** Names the tray for assistive tech, and is the header while no counted row exists. */
  label: string;
  /** The live "n of m" line. */
  summary(s: TraySummary): string;
  /** Where keyboard focus goes when the tray hides with focus inside it (the screen's Upload button). */
  focusFallback?: () => HTMLElement | null | undefined;
}

export interface TrayRow {
  el: HTMLElement;
  /** Shows a running job: its name, a bar and a Cancel button. Returns that button (for focus). `hint` is a line that stays under the bar while it runs. */
  run(name: string, onCancel: () => void, cancelLabel?: string, hint?: string): HTMLButtonElement;
  /** `share` is 0..1 and leaves the bar alone when absent; `name` renames the row. */
  progress(p: { share?: number; status?: string; name?: string; hint?: string }): void;
  /** Finished: the bar fills and the row stays (same height) until the tray clears its finished rows. */
  done(): void;
  /** A plain message that stays until dismissed, with Try again when `retry` is given. */
  fail(text: string, retry?: () => void, onDismiss?: () => void): void;
  /** "dup" counts as finished; "note" stays (and counts as done, unless `pending`: a question still waiting for its answer, not done). A string becomes the message, a node is used as is. Returns Dismiss. */
  note(kind: "dup" | "note", body: Node | string, o?: { actions?: Node[]; onDismiss?: () => void; dismissLabel?: string; pending?: boolean }): HTMLButtonElement;
  remove(): void;
}

export interface Tray {
  el: HTMLElement;
  /** A new row; `silent` rows are not counted in the summary. */
  add(o?: { silent?: boolean }): TrayRow;
}

type State = "run" | "done" | "fail" | "note";

let seq = 0;

/** A message as one line of speech: a space after each paragraph or item, or they run together. */
function spoken(n: Node): string {
  const c = n.cloneNode(true) as HTMLElement;
  c.querySelectorAll?.("p, li").forEach((e) => e.append(" "));
  // ASCII whitespace only: \s would also turn the no-break spaces that hold "102 MB" together into plain ones.
  return (c.textContent ?? "").replace(/[\x20\x09-\x0d]+/g, " ").trim();
}

export function mountTray(host: HTMLElement, opts: TrayOptions): Tray {
  const listId = `tray-list-${++seq}`;
  const sum = h("span", { class: "tray-sum", "aria-live": "polite" });
  const list = h("div", { class: "tray-list", id: listId });
  const toggle = h("button", { type: "button", class: "ib tray-toggle", "aria-expanded": "true", "aria-controls": listId, "aria-label": t("admin.media.tray_collapse") }, icon("chev"));
  const el = h("section", { class: "tray", "aria-label": opts.label, hidden: true }, h("div", { class: "tray-head" }, sum, toggle), list);
  // Room at the very end of the page, so what sits under the tray can be scrolled clear of it.
  const gap = h("div", { class: "tray-gap", "aria-hidden": "true" });
  // Messages are spoken from regions that always exist and never hide: words written into a box
  // that has just been unhidden are often not read. One element per message, so a message is read
  // once when it appears and never again on a progress tick.
  const errLive = h("div", { class: "sr", "aria-live": "assertive" });
  const noteLive = h("div", { class: "sr", "aria-live": "polite" });
  host.append(el, gap, errLive, noteLive);
  const root = document.documentElement;
  const ro = new ResizeObserver(() => {
    // Only a showing, attached tray owns --tray-h; another tray later must not inherit a stale value.
    if (!el.isConnected) {
      ro.disconnect();
      root.style.removeProperty("--tray-h");
      return;
    }
    gap.classList.toggle("is-on", !el.hidden);
    gap.style.setProperty("--tray-h", `${el.offsetHeight}px`);
    // Toasts rise above the tray while it shows (components.css), so neither hides the other.
    if (el.hidden) root.style.removeProperty("--tray-h");
    else root.style.setProperty("--tray-h", `${el.offsetHeight}px`);
  });
  ro.observe(el);

  /** The list ends after its last whole row under the CSS cap, so a row (or its button) is never cut through. */
  const fit = (): void => {
    list.style.maxHeight = "";
    const cap = parseFloat(getComputedStyle(list).maxHeight);
    if (!(cap > 0) || list.scrollHeight <= cap) return;
    let end = 0;
    for (const r of list.children) {
      const bottom = (r as HTMLElement).offsetTop - list.offsetTop + (r as HTMLElement).offsetHeight;
      if (bottom > cap) break;
      end = bottom;
    }
    if (end > 0) list.style.maxHeight = `${end}px`;
  };
  // A row changes height when it turns into a message; the window changes the rows' width.
  const fitRo = new ResizeObserver(fit);

  /** Runs a change that may remove or replace the focused control; focus then moves on instead of dropping to the page. */
  const keepFocus = (change: () => void): void => {
    const was = document.activeElement as HTMLElement | null;
    if (!was || !el.contains(was)) return change();
    const before = [...list.querySelectorAll<HTMLElement>(".tray-row")];
    const at = before.findIndex((r) => r.contains(was));
    change();
    if (was.isConnected && !was.closest("[hidden]")) return;
    const buttons = (r: HTMLElement): HTMLElement | null => r.querySelector<HTMLElement>("button");
    // The same row in its new state, then the rows after it, then those before.
    const order = [...(at >= 0 ? before.slice(at) : []), ...before.slice(0, Math.max(at, 0)).reverse()];
    const targets = [...order.filter((r) => r.isConnected).map(buttons), el.hidden ? null : toggle, opts.focusFallback?.()];
    for (const tgt of targets) {
      tgt?.focus();
      if (tgt && document.activeElement === tgt) return;
    }
  };

  const setOpen = (open: boolean): void => {
    list.hidden = !open;
    toggle.setAttribute("aria-expanded", String(open));
    toggle.setAttribute("aria-label", open ? t("admin.media.tray_collapse") : t("admin.media.tray_expand"));
  };
  toggle.addEventListener("click", () => setOpen(toggle.getAttribute("aria-expanded") !== "true"));

  const rows = new Map<HTMLElement, { state: State; counted: boolean; finished: boolean; pending?: boolean; unsay: () => void }>();
  let sweepTimer: ReturnType<typeof setTimeout> | undefined;
  /** Finished rows leave together, never one by one: a row leaving would move the rows above it (the tray sits at the bottom). */
  const sweep = (): void =>
    keepFocus(() => {
      for (const [r, i] of [...rows]) {
        if (!i.finished) continue;
        i.unsay();
        fitRo.unobserve(r);
        r.remove();
        rows.delete(r);
      }
      refresh();
    });
  const running = (): boolean => [...rows.values()].some((i) => i.state === "run");
  /** With nothing running and nothing left to read, the finished rows (and so the tray) go after a pause. */
  const later = (): void => {
    clearTimeout(sweepTimer);
    const sticky = [...rows.values()].some((i) => !i.finished && i.state !== "run");
    if (running() || sticky || ![...rows.values()].some((i) => i.finished)) return;
    sweepTimer = setTimeout(() => (running() ? undefined : sweep()), TRAY_DONE_MS);
  };
  let latest = "";
  const refresh = (): void => {
    el.hidden = rows.size === 0;
    if (el.hidden) {
      setOpen(true);
      sum.textContent = "";
      latest = "";
      return;
    }
    let done = 0;
    let failed = 0;
    let total = 0;
    for (const r of rows.values()) {
      if (!r.counted) continue;
      total++;
      if (r.state === "fail") failed++;
      else if (r.state !== "run" && !r.pending) done++;
    }
    const text = total ? opts.summary({ done, total, failed }) : opts.label;
    // Rewriting the same words would be read out again. The first words go in a frame after the
    // tray shows: a live region unhidden and written in one tick is often not announced.
    latest = text;
    if (sum.textContent === text) return;
    if (sum.textContent === "") requestAnimationFrame(() => (sum.textContent = latest));
    else sum.textContent = text;
  };

  function add(o: { silent?: boolean } = {}): TrayRow {
    const row = h("div", { class: "tray-row up-row" });
    const info = { state: "run" as State, counted: !o.silent, finished: false, pending: false, unsay: (): void => say(undefined) };
    let bar: HTMLElement | undefined;
    let track: HTMLElement | undefined;
    let nameEl: HTMLElement | undefined;
    let stateEl: HTMLElement | undefined;
    let shown = "";
    let hintEl: HTMLElement | undefined;
    let said: HTMLElement | undefined;
    const say = (region: HTMLElement | undefined, text = ""): void => {
      said?.remove();
      said = region && text ? h("p", {}, text) : undefined;
      if (said) region?.append(said);
    };

    const set = (state: State, cls: string, ...c: (Node | string)[]): void => {
      say(undefined);
      info.state = state;
      info.finished = false;
      info.pending = false;
      keepFocus(() => {
        row.className = `tray-row up-row${cls ? ` ${cls}` : ""}`;
        row.replaceChildren(...c);
        refresh();
      });
      later();
    };
    // A click moves nothing by surprise, so finished rows leave with the row the person dismissed.
    const dismiss = (onDismiss?: () => void, label?: string): HTMLButtonElement =>
      h(
        "button",
        {
          type: "button",
          class: "btn quiet",
          onclick: () => {
            api.remove();
            if (!running()) sweep();
            onDismiss?.();
          },
        },
        label ?? t("admin.media.up_dismiss"),
      );
    const share = (n: number): void => {
      if (!bar || !track) return;
      bar.style.transform = `scaleX(${n})`;
      track.setAttribute("aria-valuenow", String(Math.round(n * 100)));
    };

    const api: TrayRow = {
      el: row,
      run(name, onCancel, cancelLabel, hint) {
        nameEl = h("b", { class: "tray-name up-name" }, name);
        stateEl = h("span", { class: "tray-state up-state" });
        bar = h("i", {});
        track = h("div", { class: "tray-bar", role: "progressbar", "aria-label": name, "aria-valuemin": 0, "aria-valuemax": 100, "aria-valuenow": 0 }, bar);
        shown = name;
        const cancel = h("button", { type: "button", class: "ib tray-x", "aria-label": cancelLabel ?? t("admin.media.tray_cancel", { name }), onclick: onCancel }, icon("close"));
        share(0);
        hintEl = hint ? h("p", { class: "hint tray-hint" }, hint) : undefined;
        set("run", "", h("div", { class: "tray-line" }, nameEl, stateEl), track, ...(hintEl ? [hintEl] : []), h("div", { class: "tray-acts up-acts" }, cancel));
        return cancel;
      },
      progress(p) {
        if (p.name !== undefined && nameEl && p.name !== shown) {
          shown = p.name;
          nameEl.textContent = p.name;
        }
        if (p.status !== undefined && stateEl) stateEl.textContent = p.status;
        // The line under the bar changes or goes (an empty hint).
        if (p.hint !== undefined && hintEl) p.hint === "" ? (hintEl.remove(), (hintEl = undefined)) : (hintEl.textContent = p.hint);
        if (p.share !== undefined) share(p.share);
        // A bar alone says nothing to a screen reader; give it the words beside it.
        track?.setAttribute("aria-valuetext", [shown, stateEl?.textContent].filter(Boolean).join(" "));
      },
      done() {
        share(1);
        if (stateEl) stateEl.textContent = t("admin.media.tray_done");
        info.state = "done";
        info.finished = true;
        keepFocus(() => {
          row.querySelector(".tray-acts")?.replaceChildren(icon("check"));
          row.classList.add("is-done");
          refresh();
        });
        later();
      },
      fail(text, retry, onDismiss) {
        const acts = h("div", { class: "tray-acts up-acts" });
        if (retry) acts.append(h("button", { type: "button", class: "btn quiet", onclick: retry }, t("admin.state.retry")));
        acts.append(dismiss(onDismiss));
        set("fail", "is-err", h("p", { class: "tray-msg up-msg" }, icon("alert"), text), acts);
        say(errLive, text);
      },
      note(kind, body, o = {}) {
        const btn = dismiss(o.onDismiss, o.dismissLabel);
        const msg = typeof body === "string" ? h("p", { class: "tray-msg up-msg" }, icon(kind === "dup" ? "check" : "alert"), body) : body;
        set("note", `is-${kind}`, msg, h("div", { class: "tray-acts up-acts" }, ...(o.actions ?? []), btn));
        info.pending = o.pending === true;
        refresh();
        say(noteLive, spoken(msg));
        if (kind === "dup") {
          info.finished = true;
          later();
        }
        return btn;
      },
      remove() {
        say(undefined);
        fitRo.unobserve(row);
        keepFocus(() => {
          row.remove();
          rows.delete(row);
          refresh();
        });
        later();
      },
    };
    rows.set(row, info);
    list.append(row);
    fitRo.observe(row);
    refresh();
    later();
    return api;
  }

  return { el, add };
}
