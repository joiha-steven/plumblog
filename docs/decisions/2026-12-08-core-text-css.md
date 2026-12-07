# One core stylesheet for post text

Date: 2026-12-08. Status: accepted.

How post text is set was spread over a theme's `style.css` and a style file, so each theme had to
get Vietnamese leading, CJK line breaks, underlines and math right by itself. Spring did not: a long
formula widened a phone screen, table alignment never applied, `aligned` and `cases` fell out of
line, nested lists barely indented, and Safari dropped root and integral signs.

The core now ships `core-css/text.css`, named as `core_css = ["text"]`. Spring uses it.

- It owns the metrics of text: size and scale, leading, rhythm, tracking, underlines, highlight,
  inline code, notes, lists, quotes, table alignment, math, CJK and hyphenation. Colors come from
  the `--c-*` roles, fonts and values from `--ty-*`, which a theme overrides in `:root`.
- Block code, motion, layout and the chrome stay with the theme.
- Inline elements use plain selectors, so a theme rule of the same weight still wins by order.
- `blog theme check` reports `theme.text_metric` when a theme that takes the sheet writes one of
  those metrics again on the same element: an error. A theme without the sheet gets one warning.
  Draft styles are not read, as they are never offered or shipped.
- A text font on every number in a formula is out: WebKit then loses glyphs. Only words and a
  formula that is just a number use the text font.
- Cost: Spring's inlined CSS grows by 2.8 KB raw, about 0.6 KB gzip.
