# 2026-12-09 Language chips

The owner's decision, replacing the look of `2026-12-05-language-labels` (which posts get labels,
the data and the URLs stay as decided there).

## Rule

- **What**: only the other languages a post is published in, never the one shown, as small
  outlined chips with the language's short label (`VI`, or the Traditional Chinese characters for `zh-hant`). A post in one language shows
  nothing.
- **Links**: each chip links that version, with `hreflang`; its visible code carries `lang`, and
  its name for screen readers is `lang_labels.also` plus the language's own name in its own
  `lang` ("Also in: Tieng Viet", with its Vietnamese accents).
- **Where**: after a list row (a row is one link, and a link cannot hold one), on a grid card's
  picture corner (so every card keeps its height and its date in line), and at the end of the
  post page's meta line.
- **Look**: sans, a 1px border and a small radius, so the chips never read as part of the mono
  date; 24px tall (WCAG 2.5.8) with a 44px tap area (the theme's own rule, `--tap`), wrapping
  as a line of their own at 375px. The post header uses the same chips (the audit's S5: its
  codes were plain grey text with a 25x36 tap area); hover and the theme's focus ring mark them
  as links.

## Why

The plain codes under the date (`EN` and the like) read as part of the date, and repeating the language the
reader is already in added nothing.

## Cost

No query or data change. The theme CSS grows 360 B raw at the defaults, date sheets included (budget file
`2026-12-09-spring-lang-chips-dates`).
