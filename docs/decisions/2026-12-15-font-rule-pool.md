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
- A document with a pool carries `api` 3 (`THEME_API_POOL`); every other document stays at 2. A new
  Worker accepts both everywhere a document is read: the Rust parse, the install checks in
  `packages-check.mjs` (its constants are pinned to Rust by `packages_js.rs`) and the update offers
  (`plan::apis`). The packages list names what it reads (`theme_api: {min, max}`).
- v0.1.2 and v0.1.3 accept only 2: they refuse a pooled document at install with `package.invalid`
  (and a pushed one at load, keeping the fallback theme), instead of serving book and magazine
  without their shared rules. Before anything is sent, `blog theme install` (folder or zip) reads
  the list; a site with no `theme_api` (or a lower `max`) gets the "run `blog deploy`" message, so
  nothing is uploaded and no orphan files are left in R2. The message never keys on the shape of
  a refusal: a current Worker's other refusals (bad hash, load error, inline script) say why.
  A zip from `blog theme pack` carries the same document, so it installs only on a Worker of this
  version or later. `blog deploy` keeping a pooled theme onto an older bundle is caught by the smoke
  check and rolled back, with its own message (`smoke_rolled_back_theme_newer`).
  `compat.test.mjs` proves folder, zip and pushed document against the real v0.1.3 Worker, and
  the same folder and zip, with book and magazine fonts served, on this tree's Worker.
- Packing applies only when it saves 4 KB or more, so a theme that shares little stays at api 2 and installs anywhere. A fresh `blog theme new` (it carries Spring's style typography) is pooled, so it is api 3.
- Rejected: sending the whole shape to old Workers. It would need the CLI to know each Worker's
  version, and the zip is built once for every site.
- Strict reading: only exact `/*f<n>*/` and `/*p<n>*/` are markers, other comments stay as written;
  a marker naming no rule fails the theme load; a sheet that already holds a marker-shaped comment
  stops the packing (no `faces_pool`, api 2).
- Result: 261,937 B to 251,841 B (-10,096 B). Cold `Theme::load` of Spring: 1.76 ms to 1.81 ms
  natively (expanding costs what parsing saved), so the cap's cost is unchanged.
- Not done: the editor variable blocks of the three styles (about 4 KB each) are also mostly the same.
