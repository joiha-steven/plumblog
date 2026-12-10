# A style choice can carry its own type (Spring's Book and Magazine)

Context: the typography engine had one font set per theme, computed at build time. Spring's styles
differ in type: Book is a serif page, Magazine a display face over a serif, Writer stays Inter. With one
set every style would load every style's fonts, or a style could not change its fonts at all.

- **Chosen: `[typography.styles.<option>.<value>]` tables in `theme.toml`.** Each is the theme's
  `[typography]` with its own keys laid over it, so a style names only what differs. The converter
  runs the engine once per table and writes the output under `fonts.by_style`; the renderer picks
  it by the site's chosen value. The engine crate does not change.
- **The style's variable block is whole**, not a difference from the core: the theme's block stays in
  the stylesheet (it holds the core defaults), and a partial block would leave the theme's tracking
  or weights showing through under another style.
- **Nothing changes for a theme with no such table**, and a choice with no table renders as before
  (tested byte for byte). Preloads follow the picked style, so a Book page preloads the serif and
  not Inter.
- **Rejected: every style's fonts in the one set.** Every page would declare faces it never uses and
  preload the wrong ones; each style's cost would be everyone's.
- **Rejected: a stylesheet-only switch (`font-family` in the style's CSS).** The set also writes the
  metric fallback faces, preload lists and per-script system stacks; a style CSS would copy
  them by hand and drift.
- **Editor:** it follows the picked style (its variables sheet carries the style's stack, the faces load after first paint). The title's line height is rounded to whole pixels in `--type-write-title`, so the frame and CodeMirror start the body on the same pixel and the page has one largest paint.
- **Edge to keep:** the editor frame chunk must stay under about 4130 B gzip (one TCP window with headers): over it, mobile Lighthouse loses a round trip (99 to 97). It is 4111 now; prefer CSS or code in a later chunk for further frame changes.
