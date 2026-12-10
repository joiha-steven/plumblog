# Spring's Book style

Context: Spring offered Writer only; Book and Magazine were drafts. The owner wants the three styles to
be enough that nobody needs another theme: a blog, a book and a magazine you can tell apart at a glance.

- **Book** is a printed page, chosen for long reads, essays and serials: warm paper (deep blue-black ink
  in the dark; every text pair measured, 5.7:1 or better), Source Serif 4 (text cut at optical size 20,
  display cut at 60, true italics, old-style figures from the face), a centred set title with a
  small ornament, a title page for each post (meta line, display title, a hairline, an
  italic standfirst), a drop cap, paragraphs indented rather than
  spaced, ragged right (a theme may not set hyphens, and justified text without them leaves rivers), a roman numeral over each section title, a home that
  is a table of contents (title, dotted leader, date; the description in roman beneath).
- **One vertical rhythm.** The unit u is the body line (`--ty-line`); every vertical space in the sheet is a
  multiple of u/2, never a hand-picked length. A chapter title has 3u above and 1u below, h3 2u and u/2, so a
  heading sits with its section. Paragraphs touch (the indent marks them); other blocks (lists, quotes,
  figures, code, tables) are u apart; a caption is u/2 under its figure. The measured gaps are in the PR.
- **Type through the engine** (decision `2026-12-10-type-per-style`): Book's size (18-20 px), leading
  (1.65), measure (30 em, about 63 characters in the serif) and set are one `[typography.styles.style.book]`
  table. The set is 286 KB of woff2 in all (latin, latin-ext, vietnamese, cyrillic, greek, the italic, the
  display cut and the code face), and a reader loads only what the page uses: the text cut, the display cut
  and the italic, about 94 KB for English. CJK and the other scripts fall back to the reader's own serif.
- **Rejected: a sans for Book's small labels.** Every label is roman or italic in the serif (small caps are a repo-wide no: hard to read with Vietnamese marks); a second
  family would cost 30 KB and break the printed-page feel.
- **Rejected: `initial-letter` for the drop cap.** It is not in Firefox and its box sits outside the
  text column in Chrome (the overflow checks flag it); a float sized in `em` is the same everywhere.
