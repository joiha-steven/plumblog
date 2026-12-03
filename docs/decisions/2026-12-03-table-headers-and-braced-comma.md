# Table header scope, corner cells as row headers, and TeX's `{,}`

2026-12-03. Reader audit: Lighthouse `td-has-header` failed on `/tranh-dong-ho` and
`/bang-tra-cuu-bot-mau`, and `0{,}5\%` read as "0, 5%".

- Every head cell is `<th scope="col">`. When the head's first cell is empty (a comparison
  table's corner), that cell becomes `<td></td>` and the first cell of each body row
  `<th scope="row">`: the failing tables were of that shape, and `scope="col"` alone leaves the
  first column's cells with no header (an empty `<th>` names nothing). Markdown has no other way
  to say "this column labels the rows", and an empty corner says it in every table we have seen.
  The spring theme styles them: `tbody th` sits on the body's rules and wraps, `thead td` keeps
  the head's line.
- `{,}` is TeX's comma with no operator spacing. pulldown-latex writes it as
  `<mrow><mo>,</mo></mrow>`, which browsers space as a separator. `mathml::compact` joins it
  with the `<mn>` on each side into one number (`1,5` without braces already is one `<mn>`), and
  elsewhere writes `<mo lspace="0" rspace="0">,</mo>`. Only plain `<mn>` merge: a number with its
  own `mathvariant` (`\mathbf{1}`) keeps it and is not joined.
- Not done here: math digits use the UA's `font-family: math` (a serif next to Inter). Markdown
  output cannot change that under a strict CSP (no `style`); it needs a theme rule.
- Stored posts keep their HTML until saved again (math and tables render at save time).
