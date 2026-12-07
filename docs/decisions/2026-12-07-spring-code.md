# spring: code blocks and inline code

Date: 2026-12-07

The owner found code on his blog hard to recognise. Measured on real posts (a Vietnamese post with
shell blocks on the drill site, an English post with Rust on the demo), light and dark, 375 and
1440 px, after the contrast pass:

- Blocks had no edge (surface 1.1:1 against the page), a 52 to 60 px band above the code even
  when the block names no language (room for a copy key), a 44 px copy pill, and long lines cut
  at the right edge with nothing showing the block scrolls (3 of 4 blocks hid 66 to 335 px).
- Inline code was the same faint surface (1.1:1).

Changed:

- A block keeps the surface and gains a hairline edge: `rule` in dark (1.9:1); in light the rule
  alone (1.5:1) did not read as an edge at 1440, so it takes 45% of `border` (2.1:1 after the
  border pass). A block with a language has a header row 36 px high, ruled off: the language
  left, the keys right. A block with no language has no row (the owner's call): its keys sit
  in the block's top corner, level with the first line, and never cover code (PM rule: at any
  width, wrapped or not, scrolled or not). highlight.js floats an empty `.key-room` as wide as the
  keys there: wrapped text flows around it and a short first line stays beside it. Chrome runs an
  unwrapped line on under a float rather than dropping it, so when the first line reaches the
  keys the room turns into a one-line block and that line starts one line down. Tried before: the
  keys half over the top edge (covered text above a block opening a list item or quote), a row on
  every block (an empty band), and the keys simply over the code (hid the end of a long first
  line, the part of an error message a reader needs). Code is always left to right
  (`direction: ltr` on the block), so on an RTL page the label, keys and fades stay in place.
- Line numbers (owner, PM review): a block of 3+ lines is numbered, 1-2 lines are not. The
  renderer (`crates/markdown/src/code.rs`) wraps each line in `<span class="ln">` (its newline
  inside, so the text, copy and highlighting are unchanged) and sets `data-digits`; the theme
  draws the numbers with a CSS counter in a sticky `::before`, no script. Generated content is
  never copied or selected, and its alt text `/ ""` keeps screen readers off it. The gutter is
  text-2, right-aligned, as wide as the last number, and stays put while the code scrolls; the
  scroll fade starts at its edge. Wrapped, a line shows its number once and continues indented
  past the gutter. Cost: 24 B raw per numbered line, about +54 B gzip for a 120-line block and
  +70 B on the demo's longest code post. highlight.js cuts its tokens again at each newline into
  fresh line spans. Terminal blocks (`console`, `terminal`, `shell-session`) show no numbers:
  the prompts already mark the commands and output lines are not code to point at.
- Copy key: 28 px high in the shared key recipe (raised, hairline), 44 px finger target kept
  (measured from the border box). Without a clipboard (plain http, an old browser) or on a
  refusal it selects the code and says so on the key (`post.code_selected`).
- Scroll edges: with the script, the code itself fades out over 4.5rem at a side where code is
  hidden (a mask set by `.more-start`/`.more-end` on scroll), clear over the last quarter, so no
  letter ends on a hard cut that reads as a mistake (a background shade alone was too faint in
  light mode). Without the script: CSS covers and shades (`background-attachment: local` vs
  `scroll`), 20% over 0.75rem. The focus ring is never masked.
- Wrap key (the owner's choice over always wrapping or never): a block wider than the column gets
  an icon key left of the copy key that switches it to wrapped lines and back, per block
  (`aria-pressed`, name from `post.wrap_code`). Scrolling stays the default because code is read
  by its lines; a wrapped line continues indented by 2ch (`text-indent: hanging each-line`), so a
  wrapped command never looks like two. The key shows only while the block overflows or is
  wrapped; keys sit absolutely, so showing, hiding or pressing it moves nothing. Its 44px target
  ends where the copy key starts. No script: the block scrolls, as before.
- Code size stays 0.875 of the body; line height 1.65 -> 1.6; padding 1em -> 0.85em.
- Inline code: accent 10% over the surface (1.28:1 light, 1.33:1 dark against the page; text
  9.8:1 and 8.4:1), inline padding only, so a paragraph line keeps its height.
- Terminal: `console` (also `terminal`, `shell-session`) reads `$ `, `# `, `% ` at a line start as
  a prompt; the lines a command carries on (after a trailing `\`) and a heredoc's body up to its
  terminator stay command; other lines are output, both in the secondary color (>= 5.7:1 on the block); `sh`
  reads a leading `$ ` as a prompt. A prompt is never selected, and the copy key copies the
  commands only, blank lines inside a command (a heredoc) kept. Syntax colors are unchanged from the contrast pass (each >= 5.3:1 on the block).

The raw CSS tripwire gains 1500 through `budgets/2026-12-07-spring-code.txt` for the keys and
fades (~9 KB gzip, budget 15 KB). The keys live in highlight.js, which only posts with code load,
so spring.js stays under the 5 KB theme script budget.
