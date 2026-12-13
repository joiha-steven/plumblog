/**
 * The frame's copy of the editor's word count (words.ts); only frame.ts imports it. The same rule as the Rust renderer
 * (crates/markdown/src/text.rs); both run crates/markdown/tests/word-cases.json.
 */

// Copy of words.ts: it keeps the shell small, and admin-build refuses a shared chunk for the frame.
// The frame loads this file only for text with Han, Kana or South-East Asian script (frame-words.ts `WIDE`): the
// ranges below are the bulk of the frame, which has to stay one TCP window (#229).

// One pass over the text. A unit is a Han or Kana character (group 1: Han, radicals, kana and their extension
// blocks, halfwidth Katakana, iteration marks; not the voicing marks 3099-309A nor the middle dot 30FB) or a
// Thai, Lao, Myanmar or Khmer character (group 2), each a word on its own (no spaces to split on), plus what
// sticks to it: combining marks and variation selectors (\p{M}, which is wider than Rust's is_mark only for a
// mark of another script, e.g. Devanagari, right after Han) and CJK or full-width punctuation. Punctuation
// elsewhere is dropped: text, not a word.
const UNIT = /(?:([\u2E80-\u2FDF\u3005-\u3007\u3040-\u3098\u309B-\u30FA\u30FC-\u30FF\u31F0-\u31FF\u3400-\u4DBF\u4E00-\u9FFF\uF900-\uFAFF\uFF66-\uFF9F\u{1B000}-\u{1B16F}\u{20000}-\u{323AF}])|([\u0E00-\u0EFF\u1000-\u109F\u1780-\u17FF]))[\p{M}\u3001-\u3004\u3008-\u303F\u30FB\u2026\uFF01-\uFF0F\uFF1A-\uFF20\uFF3B-\uFF40\uFF5B-\uFF65\uFFE0-\uFFEF]*|[\u3001-\u3004\u3008-\u303F\u30FB\u2026\uFF01-\uFF0F\uFF1A-\uFF20\uFF3B-\uFF40\uFF5B-\uFF65\uFFE0-\uFFEF]/gu;
// Markdown that is not text: links and images, highlight colors, and marks around words. Marks that
// can sit inside a word (a hyphen, a colon in a URL, a snake_case underscore) only go at a word's edge.
const SYNTAX = /!\[[^\]]*\]\([^)]*\)|\]\([^)]*\)|(?:==|@@)\{[a-zA-Z]{1,16}\}|[*`~|[\]]+/g;
const EDGE = /(^|\s)(?:[#>_^:$=+-]+|@@)|(?:[#>_^:$=+-]+|@@)(?=\s|$)/g;

/**
 * Words for the counter, and the minutes to read them; Markdown syntax does not count. Reading weight,
 * relative to 230 words/min: a spaced word weighs 1000, a CJK character 460 (500 characters/min), a
 * Thai-like character 230 (1000 characters/min); minutes are the weight over 230000, rounded up.
 */
export function countText(text: string): { words: number; minutes: number } {
  let units = 0;
  let load = 0;
  const plain = text
    .replace(SYNTAX, " ")
    .replace(EDGE, " ")
    .replace(UNIT, (_, han, sea) => (han || sea ? (units++, (load += han ? 460 : 230), " ") : ""));
  const spaced = plain.split(/\s+/).filter(Boolean).length;
  return { words: spaced + units, minutes: Math.ceil((spaced * 1000 + load) / 230000) };
}
