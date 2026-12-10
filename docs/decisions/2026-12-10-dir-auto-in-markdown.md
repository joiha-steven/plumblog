# Markdown writes dir="auto" on list items and table cells

Status: Accepted

On a right-to-left page a list item or cell written in another script (an English line in an
Arabic post) kept the page's direction: its full stop landed on the wrong end and a numbered
marker read `Five .5`. A browser draws a list marker by the list's direction, not the item's, so
no stylesheet can fix it (`unicode-bidi: plaintext` on `li` leaves the marker on the wrong side).

The renderer writes `dir="auto"` on `<li>` (also footnote items) and on `<td>`/`<th>`, and the
comment renderer on `<li>`. The attribute always has that value, never an author's. Paragraphs
and headings are left to the theme's `unicode-bidi` rules (Spring, #740).

Stored posts keep their rendered HTML until saved or re-rendered: `blog posts rerender` brings the
rest. Cost: a few bytes per item, and one fixture-corpus change.
