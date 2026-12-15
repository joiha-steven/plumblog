# Font rules a style shares are stored once in the pushed document

Status: Accepted

Spring's push document sat 207 B under `pushed::MAX_DOCUMENT` (#932), and the cap is a cold-start CPU
budget, so it stays. The largest single block was `fonts.by_style`: each style's `faces_css` repeats
most of writer's `@font-face` rules (Inter, JetBrains Mono, the fallback faces) and book and
magazine repeat each other's serif rules, about 10 KB in all.

- `blog theme push` / `check` write a shared rule once: in the style's `faces_css` it is the marker
  `/*f<n>*/` (the theme's n-th rule) or `/*p<n>*/` (entry n of the new `fonts.faces_pool`). The
  loader expands them before anything else reads the sheet, so reader CSS, the editor sheet and every
  page are byte-identical (`crates/render/tests/face_pool.rs` compares writer, book, magazine, with and
  without system fonts, in six languages). A pack that would not expand to the same bytes is not applied.
- Old documents have no markers and no pool and load as before.
- A Worker from before this loads the new document (unknown `faces_pool` is ignored, a marker is a CSS
  comment) but book and magazine lose the shared rules, so their fonts fall back to the system
  ones. `compat.test.mjs` pushes the bundled Spring to the newest pinned release's Worker (v0.1.2; v0.1.1 already refuses today's Spring for `reads`, unrelated) and checks it serves the pushed theme.
- Result: 261,937 B to 251,841 B (-10,096 B). Cold `Theme::load` of Spring: 1.76 ms to 1.81 ms
  natively (expanding costs what parsing saved), so the cap's cost is unchanged.
- Not done: the editor variable blocks of the three styles (about 4 KB each) are also mostly the same.
