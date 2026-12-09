# 2026-12-09 Date style

The owner's decision: the owner picks how dates read, in the Spring theme's options.

## Rule

- **Option** `date_style` (Reading group): `full` (April 18, 2026), `medium` (Apr 18, 2026, the
  default, so nothing changes for a site that never picks), `short` (numbers only, in the
  language's own order: 4/18/2026, 18/4/2026, 2026/4/18, 2026. 4. 18.).
- **Everywhere** a reader sees a date: list rows (home, tag, series, author, archive, search),
  the post page, related posts and comments. `<time datetime>` stays ISO.
- **Per language, from locale files**: `crates/render/src/date.rs` fills the page language's
  `[date]` pattern (`full`, `short` for medium, `numeric`) with the day, the month (a
  `month_long_N` name, a `month_N` name, or the number) and the year. Adding a language is a
  locale file, never code. In Chinese, Japanese and Korean full and medium are the same.
- **Admin**: each choice's label carries the date it renders for 2026-04-18 in the owner's
  language; `crates/render/tests/dates_langs.rs` checks every label against the rendered date,
  so an example can never drift from the code.
- **Layout**: a full date can outgrow the writer list's date column (15 characters; "18 de
  septiembre de 2026" is 24), so the full choice ships `styles/date-full.css`, which lets it wrap
  there between words.

## Cost

No query or data change. `styles/date-full.css` ships only with the full style (41 B raw; budget
file `2026-12-09-spring-lang-chips-dates`, measured with it on).
