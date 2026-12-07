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

- A block keeps the surface and gains a hairline edge (`rule`, 1.5:1 light, 1.9:1 dark). A header
  row 36 px high, ruled off, only when the block names its language: the name left, the copy key
  right. Without a language there is no band; the copy key sits on the block's top edge, half
  above it, so it never covers a line at any scroll position (padding alone cannot do that: a
  long line runs under anything inside the scroller's box).
- Copy key: 28 px high in the shared key recipe (raised, hairline), 44 px finger target kept.
- Scroll edges: CSS-only covers and shades (`background-attachment: local` vs `scroll`), so a
  shade shows at a side only while code is hidden past it. No script, no layout shift.
- Code size stays 0.875 of the body; line height 1.65 -> 1.6; padding 1em -> 0.85em.
- Inline code: accent 10% over the surface (1.28:1 light, 1.33:1 dark against the page; text
  9.8:1 and 8.4:1), inline padding only, so a paragraph line keeps its height.
- Terminal: `console` (also `terminal`, `shell-session`) reads `$ `, `# `, `% ` at a line start as
  a prompt and other lines as output, both in the secondary color (>= 5.7:1 on the block); `sh`
  reads a leading `$ ` as a prompt. A prompt is never selected, and the copy key copies the
  commands only. Syntax colors are unchanged from the contrast pass (each >= 5.3:1 on the block).
