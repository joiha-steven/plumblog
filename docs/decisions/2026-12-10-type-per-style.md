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
- **Known limit:** the admin's editor still takes the theme's own set whatever style is picked.
