# spring: reading typography pass

Date: 2026-12-07

Measured first on real posts (a long Vietnamese essay, English, Japanese and Chinese posts) at 375,
768 and 1440 px, light and dark. Kept, because they already met the target: body 17 to 19 px,
line height 1.7 (Vietnamese stacked marks clear the line above by 6.4 px on phones), 67 characters
per line on desktop, contrast 17.6:1 body and 6.2:1 secondary, balanced headings, `pretty`
paragraphs, tabular figures in tables and dates, English hyphenated on phones only, Vietnamese never.

Changed:

- One spacing unit for posts, the body line (`--line`): paragraphs 0.75 line apart (was 0.65),
  h2 2 lines above and 0.5 below, h3 1.5 and 0.25, every heading line one body line high, so
  a heading groups with the text under it.
- Japanese and Chinese: Inter's negative tracking squeezed CJK glyphs and loose line breaking let a
  line start with a small kana. Now line height 1.8, no tracking, `line-break: strict`,
  `text-autospace: normal`; Japanese headings use `word-break: auto-phrase`.
- Phones: list markers hung 4 px from the screen edge; lists are indented to keep them in the column.

Font, sizes, measure and colors are unchanged. The raw inlined-CSS tripwire in the render tests
goes from 40,000 to 41,000 bytes: spring is ~8.5 KB gzip against the 15 KB budget, and the last
40,000 had 13 bytes left. Owner's choice between 0.75 and 1 line paragraph gaps: see the PR.
