/**
 * The editor's word count and reading time. The same rule as the Rust renderer
 * (crates/markdown/src/text.rs); both run crates/markdown/tests/word-cases.json.
 * Imports nothing: frame.ts loads it before the editor chunk.
 */

// Han, Hiragana, Katakana (the voicing marks 3099-309A and the middle dot 30FB excluded), halfwidth
// Katakana and iteration marks: each one is a word on its own, there are no spaces to split on.
const CJK = /[\u3005-\u3007\u3040-\u3098\u309B-\u30FA\u30FC-\u30FF\u3400-\u4DBF\u4E00-\u9FFF\uF900-\uFAFF\uFF66-\uFF9F]|[\u{20000}-\u{2FFFF}]/gu;
// CJK and full-width punctuation, the ellipsis: text, not words.
const PUNCT = /[\u3001-\u3004\u3008-\u303F\u30FB\u2026\uFF01-\uFF0F\uFF1A-\uFF20\uFF3B-\uFF40\uFF5B-\uFF65\uFFE0-\uFFEF]/g;
const SYNTAX = /!\[[^\]]*\]\([^)]*\)|\]\([^)]*\)|==\{[a-zA-Z]{1,16}\}|[#>*_`~|[\]^:$=+-]+/g;

// Reading speed: 230 words/min for spaced text, 500 characters/min for CJK (the Rust numbers).
const WPM = 230;
const CJK_CPM = 500;

/** Words for the counter, and the minutes to read them; Markdown syntax and URLs do not count. */
export function countText(text: string): { words: number; minutes: number } {
  const plain = text.replace(SYNTAX, " ").replace(PUNCT, "");
  const cjk = plain.match(CJK)?.length ?? 0;
  const spaced = plain.replace(CJK, " ").split(/\s+/).filter(Boolean).length;
  const words = spaced + cjk;
  const den = WPM * CJK_CPM;
  const minutes = words ? Math.max(1, Math.ceil((spaced * CJK_CPM + cjk * WPM) / den)) : 0;
  return { words, minutes };
}
