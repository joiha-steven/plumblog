/** The pending-comments badge in the nav: one number, painted on every `.count[data-pending]` the shell draws. */

import type { Api } from "../api/client";
import type { CommentCounts } from "../api/model.gen";
import { badgeText } from "./logic";

let pending: number | undefined;
let asked = 0;
/** A number older than this is asked for again on the next screen change. */
const FRESH_MS = 30_000;

export function paint(): void {
  for (const el of document.querySelectorAll<HTMLElement>(".count[data-pending]")) {
    el.textContent = badgeText(pending);
    el.hidden = !pending;
  }
}

/** The badge element for the nav, filled from the last known number. */
export function badge(el: HTMLElement): HTMLElement {
  el.textContent = badgeText(pending);
  el.hidden = !pending;
  return el;
}

export function setPending(n: number): void {
  pending = n;
  paint();
}

/** Asks for the count unless it is fresh; a failure leaves the last number (the badge is a hint, not a state). */
export async function refreshPending(api: Api, force = false): Promise<void> {
  if (!force && Date.now() - asked < FRESH_MS) return;
  asked = Date.now();
  const r = await api.call<CommentCounts>("GET", "/api/v1/comments/counts");
  if (r.ok) setPending(r.value.pending);
  else asked = 0;
}
