# spring: reading typography and contrast pass

Date: 2026-12-07

Measured first on real posts (a long Vietnamese essay, English, Japanese and Chinese posts) at 375,
768 and 1440 px, light and dark. Kept, because they already met the target: body 17 to 19 px,
line height 1.7 (Vietnamese stacked marks clear the line above by 6.4 px on phones), 67 characters
per line on desktop, balanced headings, `pretty` paragraphs, tabular figures in tables and dates,
English hyphenated on phones only, Vietnamese never.

Changed:

- One spacing unit for posts, the body line (`--line`): paragraphs 0.75 line apart (was 0.65;
  the owner chose this over a full line), h2 2 lines above and 0.5 below, h3 1.5 and 0.25, every
  heading line one body line high, so a heading groups with the text under it.
- Japanese and Chinese: Inter's negative tracking squeezed CJK glyphs and loose line breaking let a
  line start with a small kana. Now line height 1.8, no tracking anywhere (post title,
  headings, standfirst, list and card titles, pager, related posts, site name, in every style
  option: one reset names each selector that tightens tracking, and a render test fails when a
  new one is missing), `line-break: strict`, `text-autospace: normal` except in code and kbd (it added 2 px
  after a kanji run in a 16 px code line, shifting monospace columns); Japanese headings use
  `word-break: auto-phrase`.
- Phones: list markers hung 4 px from the screen edge; lists are indented to keep them in the column.
- Contrast is held to a reading band instead of maximised (owner: harsh contrast tires the eyes,
  too little loses lines and edges). Dark: background a dark grey, not black (#151215 -> #1b181b);
  body text 15.0:1 -> 11.7:1; secondary 6.9 -> 6.4; accent 9.2 -> 7.7. Light: a warm off-white
  instead of white; body 17.6:1 -> 14.0:1; secondary 6.2 -> 6.4. Both: control edges, quote bars
  and table row lines (`border`) 1.5:1 -> at least 3:1 on the page, the code/table surface and
  fields (light 3.1 to 3.4); hairlines (`rule`, section dividers) stay
  quiet at 1.5 to 1.9:1, since they separate rather than carry meaning; link underlines 70% accent,
  at least 3.8:1 (was 2.5 to 2.9). Syntax, callout and highlight colors re-checked: all >= 4.5:1.

Font, sizes and measure are unchanged. The raw inlined-CSS tripwire in the render tests keeps
its 40,000-byte base and gains 1,000 through `budgets/2026-12-07-spring-typography.txt` (a new
`theme-css` key in `scripts/budget`, read by `crates/render/tests/css_cap`): spring is ~8.5 KB
gzip against the 15 KB budget, and the last 40,000 had 13 bytes left.
