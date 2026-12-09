# A core sheet for the reading layout, and one specimen post

Date: 2026-12-09. Status: accepted. Part of #610 (level 3 of the typography plan).

The text column and what may leave it was Spring's alone: a `figure.wide` rule that nothing ever
produced, a table that scrolled inside the column however much room the screen had, and no
word on notches. A second theme would have to redo all of it, and the editor has nothing to match.

- New core sheet `layout` (`core_css = ["motion", "text", "layout"]`), opt-in like the others.
  It reads the column (`--lay-measure`) and side margin (`--lay-gutter`) from the theme and gives
  breakouts a single width, `--lay-x`, never past the margins or a notch (`env(safe-area-inset-*)`).
- The author asks for room with the address: `![alt](src#wide "caption")` or `#full`. A hint in the
  address needs no new syntax, survives any editor, and is stripped before the address is stored in
  the page. Stored posts have none, so they do not change. Tables and code ask for nothing: when the page is built (so stored posts get it) a code block is
  `wide` when a line is over 72 columns (CJK letters count two) and a table when it has five or
  more columns, or the longest unbreakable piece of each column (a word or a code span; CJK letters break anywhere) sums to over 72, or one piece is over 72. A term plus a long sentence wraps and stays plain. Only those use the room, and only they clear a sidenote.
- Only top-level children of `.prose` break out: a table in a list or a callout stays in its box.
- A wide table uses a negative margin with equal padding, not a wider table: its content keeps the
  column and only scrolls over the margins. Every other table is untouched.
- Phones show `wide` edge to edge. `full` clips the page's horizontal overflow (`100vw` counts a
  classic scrollbar); a hinge (`horizontal-viewport-segments: 2`) and print switch breakouts off.
- One specimen post in six languages (en, vi, ja, zh-hans, ru, el) holds every element the
  renderer writes. It lives in `crates/worker/specimen/`, apart from the sample site, so no list,
  feed or count in an older test changes: `blog theme dev` serves it, test builds seed it on
  request. Shots, `do-giao-dien` runs and the parity check all read the same page.
- The sheet lives in `typography/sheets/layout.css`, beside `text`, with its own budget key `typography-sheet-layout`.
- Cost: 1.5 KB raw of CSS for every page of a theme that opts in; Spring's inlined CSS grew by
  +1.4 KB net (its dead phone rule for `figure.wide` is gone).
