/** The pending-comments badge in the nav: one number, painted on every `.count[data-pending]` the shell draws. */

import type { Api } from "../api/client";
import type { CommentCounts } from "../api/model.gen";
import "../dom"; // one shared chunk with i18n.ts: without it the sign-in chunks import the shell twice (+60 B gz, #229)
import { t } from "../i18n";
import { badgeText, countText } from "./logic";

let pending: number | undefined;
let cap = 0;
let asked = 0;
/** A number older than this is asked for again on the next screen change. */
const FRESH_MS = 30_000;

/** A count as shown: the number, or "999+" at the server's cap (the server stops counting there). */
export const countLabel = (n: number, c: number): string => countText(n, c, t("admin.nav.at_least", { n: c - 1 }));

const text = (): string => badgeText(pending, cap, pending === undefined ? "" : countLabel(pending, cap));

/** Over this the compact nav's badge says "99+": it is a hint that something waits, and must fit a small dot. */
const BADGE_MAX = 99;

/**
 * Paints one nav count and, beside it in the same link, the compact badge (phones and tablets show only that)
 * and the link's accessible name, which carries the number because the badge itself is hidden from assistive tech.
 */
function apply(el: HTMLElement): void {
  el.textContent = text();
  el.hidden = !pending;
  const link = el.closest("a");
  const dot = link?.querySelector<HTMLElement>(".nav-badge");
  if (dot) {
    dot.textContent = pending && pending > BADGE_MAX ? t("admin.nav.at_least", { n: BADGE_MAX }) : String(pending ?? "");
    dot.hidden = !pending;
  }
  if (link) {
    if (pending) link.setAttribute("aria-label", t("admin.nav.comments_waiting", { name: t("admin.nav.comments"), n: text() }));
    else link.removeAttribute("aria-label");
  }
}

export function paint(): void {
  for (const el of document.querySelectorAll<HTMLElement>(".count[data-pending]")) apply(el);
}

/** The count (and its compact twin) for the nav, filled from the last known number once it is in its link. */
export function badge(el: HTMLElement): HTMLElement {
  apply(el);
  return el;
}

export function setPending(n: number, c: number): void {
  pending = n;
  cap = c;
  paint();
  syncAppBadge(n);
}

interface BadgeEnv {
  nav: Partial<Pick<Navigator, "setAppBadge" | "clearAppBadge">>;
  /** `(display-mode: standalone)`: the installed app on Android and desktop. */
  displayStandalone: boolean;
  /** `navigator.standalone`: true when launched from the iOS Home Screen. */
  standalone: unknown;
}

const badgeEnv = (): BadgeEnv => ({
  nav: navigator,
  // No matchMedia (the test DOM, very old engines): not installed, so no badge.
  displayStandalone: typeof matchMedia === "function" && matchMedia("(display-mode: standalone)").matches,
  standalone: (navigator as { standalone?: unknown }).standalone,
});

/**
 * The installed app's icon shows the pending count; a browser tab has no icon to badge, so it is left alone.
 * A browser without the API, or one that refuses (iOS asks for notification permission first), is no error:
 * the badge is a hint, the nav count is the state.
 */
export function syncAppBadge(n: number, env?: BadgeEnv): void {
  try {
    const e = env ?? badgeEnv();
    if (!e.displayStandalone && e.standalone !== true) return;
    const done = n > 0 ? e.nav.setAppBadge?.(n) : (e.nav.clearAppBadge?.() ?? e.nav.setAppBadge?.(0));
    done?.catch(() => {});
  } catch {
    // The badge is a hint; whatever the browser did, the count on screen is the state and must still draw.
  }
}

/** The count is no longer this person's to see (signed out): take it off the icon. */
export const clearAppBadge = (e?: BadgeEnv): void => syncAppBadge(0, e);

/** Asks for the count unless it is fresh; a failure leaves the last number (the badge is a hint, not a state). */
export async function refreshPending(api: Api, force = false): Promise<void> {
  if (!force && Date.now() - asked < FRESH_MS) return;
  asked = Date.now();
  const r = await api.call<CommentCounts>("GET", "/api/v1/comments/counts");
  if (r.ok) setPending(r.value.pending, r.value.cap);
  else asked = 0;
}
