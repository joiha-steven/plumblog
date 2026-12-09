# 2026-12-09 Date style

The owner's decision: the owner picks how dates read, in the Spring theme's options.

## Rule

- **Option** `date_style` (Reading group): `full` (April 18, 2026), `medium` (Apr 18, 2026, the
  default, so nothing changes for a site that never picks), `short` (ISO 2026-04-18 in every
  language). Short is not numbers in the language's order: 6/1 in English is 1/6 in Vietnamese,
  so a reader of a site in several languages could not tell; ISO reads one way and sorts.
- **Everywhere** a reader sees a date: list rows (home, tag, series, author, archive, search),
  the post page, related posts and comments. `<time datetime>` stays ISO.
- **Per language, from locale files**: `crates/render/src/date.rs` fills the page language's
  `[date]` pattern (`full`, `medium`) with the day, the month (a `month_long_N` or `month_N`
  name) and the year. Adding a language is a locale file, never code. The medium pattern was
  named `date.short` before the option; it is `date.medium` now, so the names say what they
  hold. In Chinese, Japanese and Korean full and medium are the same, and their help says so.
- **Admin**: each choice's label carries the date it renders for 2026-04-18 in the owner's
  language; `crates/render/tests/dates_langs.rs` checks every label against the rendered date,
  so an example can never drift from the code.
- **Layout**: the writer list's date column follows the style. Medium fits 15 mono characters
  (9 x `--t-xs`); full ships `styles/date-full.css`, which widens it to 11.2 x `--t-xs` for
  "September 28, 2026" (18) and lets a longer date wrap between words ("18 de septiembre de
  2026" is 24); short ships `styles/date-short.css`, which narrows it to 6 x `--t-xs` for the 10
  ISO characters. On phones the date sits under the excerpt, so no style costs width there.

## Cost

No query or data change. Each style's sheet ships only with that style (budget file
`2026-12-09-spring-lang-chips-dates`, measured with full on, the larger).
