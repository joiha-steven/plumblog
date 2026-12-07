# One word-counting rule for CJK text

Date: 2026-12-08. Issue #535.

## Decision

- A word is a run of non-space characters, except each Han, Hiragana or Katakana character
  (full and halfwidth) is a word on its own and CJK punctuation is none. Korean keeps its spaces.
- Reading time: 230 words a minute for spaced text, 500 characters a minute for CJK (about 2.2
  characters per word, the same ratio the excerpt uses). 1,000 Japanese characters read in 2 minutes.
- Excerpt: a spaced word costs 2 half-words, a CJK character 1, so `excerpt_words` shows about the
  same amount of text in any script. A cut in CJK text moves back to the last U+3002, U+FF01 or U+FF1F when that
  lies in the last quarter of the budget.
- Rust (`crates/markdown/src/text.rs`; the theme's `cut_words` calls it) and the admin
  (`web/admin/src/editor/words.ts`, repeated in `frame.ts`) run `crates/markdown/tests/word-cases.json`.

## Why

Counting by spaces made a Japanese paragraph one word, so the editor's count, the word goal and
the auto excerpt were wrong for ja and zh.

## Limits

Stored excerpts keep the length they were saved with until the post is saved again. The admin does
not count Thai-like scripts per character as the renderer does.
