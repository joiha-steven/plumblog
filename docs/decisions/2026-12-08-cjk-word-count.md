# One word-counting rule for CJK text

Date: 2026-12-08. Issue #535.

## Decision

- A word is a run of non-space characters, except each Han, Hiragana or Katakana character
  (full and halfwidth, with the Kana, Katakana Phonetic, Radicals and Extension B-H blocks) is a word
  on its own and CJK punctuation is none. Combining marks and variation selectors stay with the
  character before them. Korean, Thai, Lao, Khmer and Myanmar keep counting by spaces, as before.
- Reading time: 230 words a minute for spaced text, 500 characters a minute for CJK (about 2.2
  characters per word, the same ratio the excerpt uses). 1,000 Japanese characters read in 2 minutes.
- Excerpt: a spaced word costs 2 half-words, a CJK character 1, so `excerpt_words` shows about the
  same amount of text in any script. A cut in CJK text moves back to the last U+3002, U+FF01 or U+FF1F when that
  lies in the last quarter of the budget.
- Rust (`crates/markdown/src/text.rs`; the theme's `cut_words` calls it) and the admin
  (`web/admin/src/editor/words.ts`, and its copy `frame-count.ts` for the frame, which may not share a module with the editor) run `crates/markdown/tests/word-cases.json`.

## Why

Counting by spaces made a Japanese paragraph one word, so the editor's count, the word goal and
the auto excerpt were wrong for ja and zh.

## Limits

Stored excerpts keep the length they were saved with until the post is saved again. Thai, Lao,
Khmer and Myanmar have no spaces between words and no dictionary here: a Thai sentence written
without spaces is one word, and a space-separated Thai text counts and cuts by its spaces. A
Markdown mark glued inside a word (`a*b*c`, `a_b`) is not read the way the renderer reads it.
