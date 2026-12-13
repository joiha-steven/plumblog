/**
 * The frame's word count for text in spaced scripts, which is nearly all text: the Han, Kana and South-East Asian ranges
 * of frame-count.ts cost 200 B of the frame's one TCP window, so that file loads only for text that has such a character
 * (`WIDE`, a superset of its ranges: a miss would count wrongly, a false hit only costs the load). Same rule as words.ts
 * and the Rust renderer; tools/admin-test/word-count.test.mjs runs the shared cases through both paths.
 */

// Markdown that is not text: links and images, highlight colors, and marks around words. Marks that
// can sit inside a word (a hyphen, a colon in a URL, a snake_case underscore) only go at a word's edge.
const SYNTAX = /!\[[^\]]*\]\([^)]*\)|\]\([^)]*\)|(?:==|@@)\{[a-zA-Z]{1,16}\}|[*`~|[\]]+/g;
const EDGE = /(^|\s)(?:[#>_^:$=+-]+|@@)|(?:[#>_^:$=+-]+|@@)(?=\s|$)/g;

// Thai to Khmer (a superset of Thai, Lao, Myanmar and Khmer), the ellipsis (dropped inside a word), CJK blocks, kana and full-width forms, and the high
// surrogates of the kana supplement (U+1B000) and of planes 2 and 3 (a plain class: no `u` flag, a shorter source).
export const WIDE = /[\u0E00-\u17FF\u2026\u2E80-\uABFF\uF900-\uFFEF\uD82C\uD840-\uD88F]/;

export const strip = (text: string): string => text.replace(SYNTAX, " ").replace(EDGE, " ");

export function spacedCount(text: string): { words: number; minutes: number } {
  const words = strip(text).match(/\S+/g)?.length ?? 0;
  return { words, minutes: Math.ceil(words / 230) };
}
