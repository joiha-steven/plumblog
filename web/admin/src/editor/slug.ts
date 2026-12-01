/**
 * Slugs, with no UI text: the tag picker (tags/pick.ts) uses this too, so the Tags screen does not
 * carry the editor's sync code or its text area. The rule is the server's (issue #245): Latin folds
 * to ASCII, other scripts keep their letters (lowercase, NFKC), the URL percent-encodes them.
 */

/** Posts and pages; tags, series and authors take `TAXON_SLUG`. Counted in code points, as the server does. */
export const MAX_SLUG = 100;
export const TAXON_SLUG = 64;

/** Latin letters NFD does not split into a base and a mark. */
const LATIN: Record<string, string> = { "\u{df}": "ss", "\u{1e9e}": "ss", "\u{e6}": "ae", "\u{c6}": "ae", "\u{153}": "oe", "\u{152}": "oe", "\u{f8}": "o", "\u{d8}": "o", "\u{142}": "l", "\u{141}": "l", "\u{fe}": "th", "\u{de}": "th", "\u{f0}": "d", "\u{d0}": "d", "\u{111}": "d", "\u{110}": "d" };
const IS_LATIN = /\p{Script=Latin}/u;
const IS_MARK = /^[\p{Mn}\p{Mc}]$/u;
/** The non-ASCII chars the server keeps: letters, decimal and letter numbers, marks after one of them. */
const KEPT = /^[\p{Ll}\p{Lo}\p{Lm}\p{Nd}\p{Nl}]$/u;
const SEG = "[\\p{Ll}\\p{Lo}\\p{Lm}\\p{Nd}\\p{Nl}][\\p{Ll}\\p{Lo}\\p{Lm}\\p{Nd}\\p{Nl}\\p{Mn}\\p{Mc}]*";
const SLUG = new RegExp(`^${SEG}(?:-${SEG})*$`, "u");

/** Whether the server takes `s` as a slug of at most `max` chars (NFKC, lowercase, single inner hyphens). */
export const isSlug = (s: string, max = MAX_SLUG): boolean => {
  const cps = [...s];
  return cps.length > 0 && cps.length <= max && s === s.normalize("NFKC") && SLUG.test(s) && cps.every((c) => c.toLowerCase() === c);
};

/** One char of the title as slug text: "" drops it, "-" separates. `after`: a kept non-Latin char precedes. */
const piece = (c: string, after: boolean): string => {
  if (/[a-z0-9]/i.test(c)) return c.toLowerCase();
  if (LATIN[c]) return LATIN[c];
  if (IS_MARK.test(c)) return after ? c : "";
  if (IS_LATIN.test(c)) {
    const f = c.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
    return /^[a-z0-9]+$/.test(f) ? f : "-";
  }
  const l = c.toLowerCase();
  return [...l].length === 1 && KEPT.test(l) ? l : "-";
};

/**
 * A URL slug from a title, at most `max` chars with the tail. `n` above 1 adds `-n`; a string adds
 * itself (`randomTail`). Nothing kept (emoji, punctuation, empty) gives "untitled".
 */
export const slugify = (title: string, n: number | string = 1, max = MAX_SLUG): string => {
  const tail = typeof n === "string" ? `-${n}` : n > 1 ? `-${n}` : "";
  let out = "";
  let after = false;
  // NFKC: full-width `\u{ff21}\u{ff22}\u{ff23}` and ligatures like `\u{fb01}` become plain letters, as the server requires.
  for (const c of title.normalize("NFKC")) {
    const p = piece(c, after);
    if (p === "") continue;
    after = p !== "-" && !/^[a-z0-9]+$/.test(p);
    out += p;
  }
  const cps = [...out.normalize("NFKC").replace(/-+/g, "-").replace(/^-/, "")];
  // A cut never splits a surrogate pair (code points); a mark it leaves stays after its base.
  const s = cps
    .slice(0, max - tail.length)
    .join("")
    .replace(/-+$/, "");
  return (s || "untitled") + tail;
};

const ALPHABET = "abcdefghijklmnopqrstuvwxyz0123456789";

/** Six random `a-z0-9` chars for a slug every numbered try found taken. `bytes`: for tests. */
export const randomTail = (bytes: (n: number) => Uint8Array = (n) => crypto.getRandomValues(new Uint8Array(n))): string => {
  let s = "";
  while (s.length < 6) {
    // 252 = 7 * 36: bytes at or above it are dropped, so each char is equally likely.
    for (const b of bytes(12)) if (b < 252 && s.length < 6) s += ALPHABET[b % 36];
  }
  return s;
};

/** Random tails tried after the numbered ones, before giving up. */
export const RANDOM_TRIES = 3;
