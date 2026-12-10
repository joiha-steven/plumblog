/** Moving one item in an ordered list by one place (sections, a post's tags), and the spoken result. */

import { h } from "./dom";

/** `a` with the item at `i` moved by `d` (-1 earlier, +1 later); null when that falls off an end. */
export function shift<T>(a: readonly T[], i: number, d: -1 | 1): T[] | null {
  const j = i + d;
  if (i < 0 || j < 0 || j >= a.length) return null;
  const out = [...a];
  const [x] = out.splice(i, 1);
  out.splice(j, 0, x as T);
  return out;
}

/** Says `text` in the page's one polite live region (ui-extra.ts makes it); emptied first so the same text twice is still read. */
export function announce(text: string): void {
  const live = document.getElementById("live") ?? document.body.appendChild(h("div", { id: "live", class: "sr", role: "status", "aria-live": "polite", "aria-atomic": "true" }));
  live.textContent = "";
  setTimeout(() => (live.textContent = text), 50);
}
