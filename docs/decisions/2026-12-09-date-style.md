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

- **Hide the year** (toggle `date_hide_year`, off by default): a date in the site's current
  year drops its year (`[date]` patterns `full_no_year` and `medium_no_year`: Apr 18, 18 thg 4;
  short becomes 04-18). Older dates keep it.

## The current year and the page cache

Pages are cached by content version, and a page rendered on Dec 31 must not still say "Apr 18"
on Jan 1. Options weighed:

- **Year in the page cache key**: every key changes on Jan 1 by itself, but the key format is
  shared by Rust and the JS entry and pinned in 24 places across 8 worker tests, and a reader's
  New Year is not UTC's.
- **Render reads the clock**: two renders of one content version could differ, which breaks
  the rule that cached bytes never drift (and the ETag with it).
- **Chosen: a stored setting.** The daily cron run (03:10 UTC) writes `this_year` =
  `settled_year(now)`: the UTC year of now, or null when now is within 60 hours of a New Year
  (Dec 29 12:00 to Jan 3 12:00 UTC). It writes only when the value changes, so twice a year,
  and like any setting the write bumps the content version, so every cached page is redrawn.
  Render hides a year only when it equals the stored one; null hides none.

Why 60 hours: readers live from UTC-12 to UTC+14. The first New Year is Dec 31 10:00 UTC; the
Dec 30 run already stores null, and if it is missed the Dec 31 run still comes first. The last
New Year is Jan 1 12:00 UTC; the next year is stored on Jan 4, after it. Around New Year every
date shows its year for a few days, which is always correct. A site that has never had a daily
run (or turns the toggle on before one) gets the settled year from any theme or plugin option
save, in the same batch and written as the daily run writes it (only when it differs, never near
New Year), so turning the toggle on takes effect at once.

**A stopped daily run.** A stored year Y is right only until `settled_until(Y)`, Dec 29 12:00
UTC of Y, whatever wrote it. The row every request already reads (`site`, with `next_due_at`)
now carries `this_year` by a subselect, so no new query: from that instant the first request
goes to wasm (as for a due scheduled post, `pages/due.rs`, `entry.mjs`), which stores null; the
write bumps the content version, so no cached page keeps a yearless date. The write may fail, so
whether the year is live is also part of every page's identity: each path computes `-y`
(`year::tag_at`, at its own clock reading) from the site row it already reads (`Db::head` for
pages and the cron, `theme_package::prepare` for search, the settings read for the preview)
while a stored year is before its end (`pages/year.rs`, twin `yearTag` in `entry.mjs`), and that tag joins the theme tag in the
page key, the stored copy's key and the `ETag`. At the cutoff every key changes by itself: a
miss, a render that drops the stale year (the page builder uses `this_year` only under `-y`),
and a new ETag, whether or not the write succeeded. Render itself still reads no clock: the
year's state is an input fixed where that row was read, passed down explicitly (no
per-isolate state, so a fresh or idle isolate cannot get another request's year). A known,
safe race: for a search, `entry.mjs` (its key) and wasm (its render) read the year separately,
so across the cutoff, or when wasm's `site_head` read fails, a search page with full dates can
be stored under the `-y` key. It only ever shows more years, never a wrong one, and the next
version or cutoff moves the key. Rejected: storing the
day it was written and ignoring a value over 2 days old at render. Render would read the clock
(two renders of one version could differ), pages cached under the old version (edge `s-maxage`
of a year) would still be served, and the daily run writes only on change, so a healthy site's
value is always older than 2 days. The expiry is exact and needs neither. Deploys set the cron
on every path: `blog deploy` (`crates/cli/src/deploy.rs`, `cron()`, fails loudly as
`deployed_cron_failed` with `cli.error.cron_failed`) and the Deploy button's generated config
(`crates/cli/src/deploy_button.rs`, `triggers.crons`).

## Cost

No new query on a page: `this_year` comes with the settings every page reads. The daily run
makes one more write (a no-op except twice a year). Each style's sheet ships only with that style
(budget file `2026-12-09-spring-lang-chips-dates`, measured with full on, the larger).
