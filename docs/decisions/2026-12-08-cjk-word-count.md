# One word-counting rule for CJK text

Date: 2026-12-08. Issue #535.

## Decision

- A word is a run of non-space characters, except each Han, Hiragana or Katakana character
  (full and halfwidth, with the Kana, Katakana Phonetic, Radicals and Extension B-H blocks) is a word
  on its own and CJK punctuation is none. Combining marks and variation selectors stay with the
  character before them. Korean keeps its spaces. Thai, Lao, Khmer and Myanmar keep counting each
  character as a word, as before this change (no dictionary here), spaces or not.
- Reading time: 230 words a minute for spaced text, 500 characters a minute for CJK (about 2.2
  characters per word, the same ratio the excerpt uses), 1,000 characters a minute for Thai-like
  scripts. 1,000 Japanese characters read in 2 minutes.
- Excerpt: a spaced word costs 2 half-words, a CJK character 1, so `excerpt_words` shows about the
  same amount of text in any script; a Thai-like character costs 2, so those excerpts are cut by
  character exactly as before. A cut in CJK text moves back to the last U+3002, U+FF01 or U+FF1F when that
  lies in the last quarter of the budget.
- Rust (`crates/markdown/src/text.rs`; the theme's `cut_words` calls it) and the admin
  (`web/admin/src/editor/words.ts`, and its copy `frame-count.ts` for the frame, which may not share a module with the editor) run `crates/markdown/tests/word-cases.json`.

## Why

Counting by spaces made a Japanese paragraph one word, so the editor's count, the word goal and
the auto excerpt were wrong for ja and zh.

## Limits

Stored excerpts keep the length they were saved with until the post is saved again. Thai, Lao,
Khmer and Myanmar are counted per character, so a Thai post reads longer than its real word count
says (about 4-5 characters per word is built into the rate). A `\p{M}` mark of another script
right after Han or Kana joins it in the admin but counts as a word in Rust. A Markdown mark glued
inside a word (`a*b*c`, `a_b`) is not read the way the renderer reads it. The editor frame is
capped at 4130 B gzip (one round trip) and the frame is now 4089 B: a change
to the counter has to be measured against it.
