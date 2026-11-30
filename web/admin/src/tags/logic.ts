/**
 * Pure parts of the tag picker (pick.ts): matching, the exact-name rule and the read budget.
 * Tested by admin-test.
 */

import { slugify } from "../editor/sync";

export interface TagLite {
  id: number;
  slug: string;
  name: string;
}

/** Tags asked for per request, and at most this many requests (1,000 tags): past that the picker stops reading. */
export const TAG_PAGE = 100;
export const TAG_PAGES = 10;
/** Matches the listbox shows; pages are read only until this many match (or the list ends). */
export const SHOWN = 8;

/** Text folded for matching: case and accents ignored, d-stroke as d. */
export const fold = (s: string): string =>
  s
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .replace(/[\u0111\u0110]/g, "d")
    .toLowerCase()
    .trim();

/** Tags not excluded whose name holds the typed text (folded), in the order given (the server's, by name). */
export function suggest(all: readonly TagLite[], exclude: readonly number[], typed: string, max = SHOWN): TagLite[] {
  const q = fold(typed);
  const out: TagLite[] = [];
  for (const tg of all) {
    if (out.length >= max) break;
    if (!exclude.includes(tg.id) && fold(tg.name).includes(q)) out.push(tg);
  }
  return out;
}

/**
 * The tag that typed text names: the same name (case and accents ignored), else the same slug,
 * which a create would be refused for anyway (409), so it is that tag.
 */
export function exactTag(all: readonly TagLite[], typed: string): TagLite | undefined {
  const q = fold(typed);
  if (!q) return undefined;
  const slug = slugify(typed);
  return all.find((tg) => fold(tg.name) === q) ?? all.find((tg) => tg.slug === slug);
}

/** Whether reading stopped at the cap with tags left on the server. */
export const capped = (pages: number, next: string | null): boolean => pages >= TAG_PAGES && next !== null;

/** Whether another page should be read for `typed`: too few matches, pages left, under the cap. */
export const wantMore = (matches: number, pages: number, next: string | null, done: boolean): boolean =>
  matches < SHOWN && !done && pages < TAG_PAGES && (pages === 0 || next !== null);
