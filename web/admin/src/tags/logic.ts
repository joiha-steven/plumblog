/**
 * Pure parts of the tag picker (pick.ts): matching, the exact-name rule, a taken slug and the read budget.
 * Tested by admin-test.
 */

export interface TagLite {
  id: number;
  slug: string;
  name: string;
  /** Read from the list; absent on a tag just created. */
  section?: boolean;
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

/** Whether two names are the same tag name: case and accents ignored, d-stroke as d. */
export const sameName = (a: string, b: string): boolean => fold(a) !== "" && fold(a) === fold(b);

/**
 * The tag that typed text names: the same name only. Never the same slug: `slugify` maps every
 * emoji-only name to "untitled", "Pho" and "Ph\u{1edf}" to "pho", and C, C++ and C# to "c", so a slug
 * match would attach a wrong tag.
 */
export function exactTag(all: readonly TagLite[], typed: string): TagLite | undefined {
  return all.find((tg) => sameName(tg.name, typed));
}

/** Numbered suffixes tried after a create the writer agreed to put at another address (-2 .. -6); random tails follow. */
export const SUFFIX_TRIES = 5;

/**
 * What a create refused for its slug does with the tag that holds it: the same name is that tag
 * (made meanwhile, or past the cap), any other name is a different tag and is never used.
 */
export const takenBy = (holder: TagLite, typed: string): "use" | "other" => (sameName(holder.name, typed) ? "use" : "other");

/** Whether reading stopped at the cap with tags left on the server. */
export const capped = (pages: number, next: string | null): boolean => pages >= TAG_PAGES && next !== null;

/** Whether another page should be read for `typed`: too few matches, pages left, under the cap. */
export const wantMore = (matches: number, pages: number, next: string | null, done: boolean): boolean =>
  matches < SHOWN && !done && pages < TAG_PAGES && (pages === 0 || next !== null);
