# Picture grid: a run of pictures is a gallery

Date: 2026-12-15. Issue #940.

Status: Accepted

A blog moving from another site has groups of up to 17 pictures that must not stack one per row.

- **Syntax (core, `crates/markdown`).** Two or more images in one paragraph with nothing else
  (consecutive lines, no blank line) become `<ul class="gallery">`, one `<li><a href=original><img></a></li>`
  each. A blank line keeps pictures stacked, so one picture alone is still a figure. One syntax only
  (PM, 2026-12-15): no hint to join pictures across paragraphs; a case the syntax cannot express comes back as a question.
  No captions (a title becomes the link's `title`). Only line breaks may separate the pictures (two on one line stay inline). A group with an unsafe address, or a video (`.mp4`, `.webm`: it draws its own player and link), stays a plain paragraph. `#wide`/`#full` on a tile's address is dropped. A tile with no alt gets the file name as its link's `aria-label` (the markdown crate has no locale, and a file name is data, not UI text).
- **Why a list of links.** A screen reader hears the count; each tile opens the original with no
  script; the keyboard tabs through the links.
- **Look (core sheet `gallery`, opt-in through `core_css`).** Like `layout`, so other themes get it
  and Spring's push document (cap 262,144 B, nearly full, #932) grows by one word in `theme.toml`
  instead of the CSS. Tiles are `aspect-ratio: 3/2` with `object-fit: cover`: the size is known before
  the picture loads (CLS 0). Spring's inlined-CSS cap grows by the sheet (`budgets/`).
- **Sizes.** The renderer gives gallery images `sizes="(min-width: 42rem) 13rem, (min-width: 32rem) 33vw, 50vw"` (a tile is a
  third of a column), not the theme's `image_sizes`, so 17 tiles do not fetch full-column variants.
- **Editor preview and `blog posts rerender`** follow with no change: the preview is a page the Worker
  renders, and rerender uses the same `stored` renderer; a post's media set is unchanged.
- **What it changes.** A paragraph of only images, one per line, rendered inline before. Measured with
  the real renderer: manhhung.me's 2026-12-14 export 0 posts, the demo backup 1 (a trashed post).
