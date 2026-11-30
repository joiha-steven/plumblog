/**
 * Slugs, with no UI text: the tag picker (tags/pick.ts) uses this too, so the Tags screen does not
 * carry the editor's sync code or its text area.
 */

const MAX_SLUG = 100;

/** A URL slug from a title: diacritics folded, `a-z 0-9` and inner hyphens, at most 100. */
export const slugify = (title: string, n = 1): string => {
  const tail = n > 1 ? `-${n}` : "";
  const s = title
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .replace(/[\u0111\u0110]/g, "d")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+/, "")
    .slice(0, MAX_SLUG - tail.length)
    .replace(/-+$/, "");
  return (s || "untitled") + tail;
};
