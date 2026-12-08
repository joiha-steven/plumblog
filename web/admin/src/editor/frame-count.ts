/**
 * The frame's copy of the editor's word count (words.ts); only frame.ts imports it. The same rule as the Rust renderer
 * (crates/markdown/src/text.rs); both run crates/markdown/tests/word-cases.json.
 */

// Copy of words.ts: it keeps the shell small, and admin-build refuses a shared chunk for the frame.

// Han, Kana and their extension blocks, halfwidth Katakana, radicals, iteration marks (the voicing
// marks 3099-309A and the middle dot 30FB excluded): each is a word on its own, there are no spaces.
const CJK = /[\u2E80-\u2FDF\u3005-\u3007\u3040-\u3098\u309B-\u30FA\u30FC-\u30FF\u31F0-\u31FF\u3400-\u4DBF\u4E00-\u9FFF\uF900-\uFAFF\uFF66-\uFF9F\u{1B000}-\u{1B16F}\u{20000}-\u{323AF}]/u;
// What sticks to the character before it: combining marks and variation selectors (Rust's is_mark and
// variation-selector sets; \p{M} is wider only for a mark of another script, e.g. Devanagari, right after Han), then CJK
// and full-width punctuation and the ellipsis (text, not words).
const MARK = "\\p{M}\\u{FE00}-\\u{FE0F}\\u{E0100}-\\u{E01EF}";
const PUNCT = "\\u3001-\\u3004\\u3008-\\u303F\\u30FB\\u2026\\uFF01-\\uFF0F\\uFF1A-\\uFF20\\uFF3B-\\uFF40\\uFF5B-\\uFF65\\uFFE0-\\uFFEF";
const UNIT = new RegExp(`${CJK.source}[${MARK}${PUNCT}]*`, "gu");
const PUNCT_RE = new RegExp(`[${PUNCT}]`, "gu");
// Markdown that is not text: links and images, highlight colors, and marks around words. Marks that
// can sit inside a word (a hyphen, a colon in a URL, a snake_case underscore) only go at a word's edge.
const SYNTAX = /!\[[^\]]*\]\([^)]*\)|\]\([^)]*\)|==\{[a-zA-Z]{1,16}\}|[*`~|[\]]+/g;
const EDGE = /(^|\s)[#>_^:$=+-]+|[#>_^:$=+-]+(?=\s|$)/g;

// Reading speed: 230 words/min for spaced text, 500 characters/min for CJK (the Rust numbers).
const WPM = 230;
const CJK_CPM = 500;

/** Words for the counter, and the minutes to read them; Markdown syntax does not count. */
export function countText(text: string): { words: number; minutes: number } {
  let cjk = 0;
  const plain = text
    .replace(SYNTAX, " ")
    .replace(EDGE, " ")
    .replace(UNIT, () => (cjk++, " "))
    .replace(PUNCT_RE, "");
  const spaced = plain.split(/\s+/).filter(Boolean).length;
  const words = spaced + cjk;
  const minutes = words ? Math.max(1, Math.ceil((spaced * CJK_CPM + cjk * WPM) / (WPM * CJK_CPM))) : 0;
  return { words, minutes };
}
