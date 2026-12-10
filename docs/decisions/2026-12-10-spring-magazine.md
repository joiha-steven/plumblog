# Spring's Magazine style

Context: Writer is a text list, Book a printed page (decision `2026-12-10-spring-book-style`). The owner
approved a third look for sites with many posts, photos and sections: a front page. Magazine was a draft
sheet; this makes it the real third style.

- **Front page, not a feed.** The nameplate is an 8px rule on the content edges, the site name in Fraunces
  (38 to 83 px, tracking -.045em), the site description as a thin standing line, then the owner's menu, the
  sections and the index pages between double rules. Home is a lead story (the pinned post, else the
  newest: picture 4:3 beside kicker, headline, deck, meta) over cards under 3px rules, 1, 2 and 3 columns by
  the list's own width (a container query, as the grid option does).
- **Kicker = the post's primary section**, from the sections data (decision `2026-12-10-sections`), a link on the
  post and plain text in a card. No sections flagged: no kickers, the pages carry none.
- **Text cards.** A post with no cover is a tinted panel with an accent underline and an italic deck, not a
  placeholder picture. Meta follows the deck right away on the lead and on text cards (on picture cards it sits
  at the foot, so dates line up across a row).
- **Type: three families, one cost.** Body Source Serif 4 (the same woff2 files as Book), headlines Fraunces
  (optical size 36, weight 700, SOFT 0, WONK 0), Inter for kickers, meta, captions and the nameplate row only
  (the same files as Writer). Magazine therefore adds only Fraunces's three files (38 KB). The set is
  `typography/sets/magazine.toml`; CJK and other scripts fall back to the reader's own sans.
  Fraunces's release zip has no license file, so its OFL text is committed as `license-fraunces.txt` and the
  font script skips a source with no `license` key.
- **Readability floor of 13 px.** Every label is `--t-xs` (13.8 px at the smallest body size), uppercase tracked
  kickers included. Nothing is set smaller.
- **The nameplate rule sits on the content edges**, not the viewport, so the rule, the double rules, the lead's rule
  and the grid share one left and right edge. The phone section row is centred when it fits and scrolls sideways
  when it does not (`justify-content: safe center`).
- **Magazine ignores `list_layout`.** Its home is always cards; tag, series, archive and author pages are text rows
  (kicker, headline, date; two columns from 56rem); a section's tag page is a front (the section name as the title,
  a lead and cards). Search stays a row list.
- **The menu button holds the languages only.** The owner's menu, sections and index pages are in the nameplate row
  (one landmark, not two); with no languages there is no button.
- **Not in this change:** the pager's "Page 2 of 5" folio and a series banner with "N parts" (the templates carry
  no page count or part count; both need core data first), and a "Latest" label on the home.
- **Rejected: a second picture size for the lead.** The lead's `sizes` hint names its own width; the stored
  variants (480w and up) cover it, so no style adds a request.
