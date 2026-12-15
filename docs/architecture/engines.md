# Cache engine and typography engine

## Cache engine

Decision `2026-12-09-cache-engine`. The pure rules (keys, headers, who may be stored, tag matching) are the crate `crates/cache`; the Worker keeps the Cache API, R2 and D1 adapters (`crates/worker/src/pages/cache.rs`, `stored.rs`, `prerender.rs`) and `js/entry.mjs` repeats the key and the tag match for hits that skip wasm.

**Model: version-keyed, no purge, no clear-cache button.** A cached answer's key names everything it depends on: `<origin>/__page/<deployed Worker version id>/v<content version><theme tag><path>`. Content version is `site.content_version`, bumped by every write that can change what a reader sees (posts, tags, series, settings, theme and plugin options and activation, redirects, comments, media);
the deployed version id changes on every deploy; the theme tag (`-t<hash>` pushed, `-p<hash>` installed) on every theme change. The page key without a deployed-version binding (an older config) is `<origin>/__page/v<content version><theme tag><path>`; the R2 copy is `pages/<id>/v<cv><tag><path>`; a public image is kept under `<origin>/__media/<id, or - without the binding>/v<content
version><path>` (no theme tag: images do not depend on it). A change therefore makes every old entry unreachable on the next request: nothing is deleted, nothing can be stale, and there is nothing for an owner to clear. A page the cron publishes (scheduled posts) bumps the version in the same step. Every hit pays one D1 read of the content version: that read is the only freshness signal, so it
cannot be skipped or kept in the isolate (that would serve stale for the length of the keep).

**Layers, nearest the reader first.**
1. Browser: pages `max-age=0, must-revalidate` with a weak `ETag` (content version, theme tag, engine version and deployed version id: a deploy changes templates and asset stamps with no content edit, so an old tag must not get a 304): a revisit is a 304 from the entry, no body. Bundled theme and plugin assets and installed packages are immutable for a year (path `/<stamp>/`,
   `crates/worker/build.rs`; packages by content hash). Media is immutable too (a URL names the same bytes).
2. Cloudflare edge, Cache API (per data centre): rendered pages, feeds, sitemap, search results (key adds `?q=`), public media. Misses fall to the next layer.
3. R2 page store (`pages/<id>/v<cv><tag><path>`): one copy per page, global, read by `entry.mjs` without wasm; the cron pre-renders the home, feeds and newest posts and deletes retired versions (`KEEP_OLD_IDS` back).
4. D1 and the wasm render: the miss path.

**Headers per kind** (`crates/cache`, pinned by `crates/cache/tests/golden.rs`):

| Kind | Cache-Control | Validator | Stored at the edge |
|---|---|---|---|
| Page, feeds, sitemap, `llms.txt`, 200 | `public, max-age=0, must-revalidate, s-maxage=31536000` | weak `ETag` | yes, and in R2 |
| Search results, 200 | `... s-maxage=86400` | none | yes (key adds the query) |
| Icon, manifest | `public, max-age=300, s-maxage=31536000` | weak `ETag` | yes |
| Redirect (rule) / stored row | page policy / `public, max-age=3600` | none | rule only if the target exists |
| 404, failed option read, failed render (500) | `no-store` | none | never |
| Bundled theme and plugin assets | `public, max-age=31536000, immutable` (`_headers`), only under `/theme/spring/<stamp>/` and `/plugin/<name>/<stamp>/`: the stamp (`crates/asset_stamp.rs`, a hash of the files) is in the path, shared by the build script and `scripts/assemble-assets`, so a file exists only under its own stamp and during a deploy an old page never gets a new file nor a new page an old one (a stamp the new deploy no longer has is a 404, not cached) | none | by Cloudflare static assets |
| Media, anonymous | `public, max-age=31536000, immutable` | R2 `ETag` | yes, keyed by version, 10 MiB cap, no Range |
| Media, signed in | `private, no-store` | none | never |
| Admin shell | `private, no-cache`, `Vary: cookie, accept-language` | none | never |
| API, MCP, anything with a session | `no-store` | none | never |

Never cached: any request with `Cookie` or `Authorization` for media; any write; a page built while a store read failed (`cacheable` false). Reader pages ignore credentials, so they are one shared copy. No response uses `stale-while-revalidate` or `stale-if-error`: they would serve old content after a change.

**Failure modes.** A failing Cache API or R2 read is a miss or a bypass (`x-plumblog-cache: bypass`) and the page is rendered; a failed R2 put is logged (`pages.store_failed`) and a failed Cache API put is a console warning; the page is still served either way. The only hard dependency is the D1 version read; if it fails the Worker answers a plain 5xx rather than guess.

**Debugging.** `x-plumblog-cache: hit|miss|store|bypass` (`store` = from R2; `miss` = rendered now and kept, anything not kept (404, no-store page, uncached redirect, search without a kept copy) is `bypass`) and `x-plumblog-version` on every answer; `x-plumblog-entry: js` means wasm did not start. Compare the `ETag` before and after a change: it must differ. A page that looks stale in a browser is
the browser's own copy or an extension: reload with the network tab open.

**Extending it safely.** A new table or write path that changes reader output must bump `content_version` in the same transaction as the write (`d1::bump`/`bump_if`) and gets a case in `tools/worker-test/cache-invalidation.test.mjs`: warm the affected URLs, make the change through the API, assert the next request. A new response kind gets its header in `crates/cache` and a line in the golden test
and the table above. Never add a purge call, a TTL that hides a change, or a key without the content version.

## Typography engine

Decision `2026-12-09-typography-engine`. Typography is the product's core: what the writer types must look like what the reader sees, in every style and theme. One engine makes every typographic value, from one source, for the reader, the admin and `blog theme check`. Nothing in it is copied by hand: values come from data, and a test or the build fails when a copy would go stale.

**Data (`typography/`).** `sets/<name>.toml` is a font set, written by hand: font stacks, the values it gives the `--ty-*` tokens, the sources (release zips pinned by sha256, the measure-only Liberation fonts among them), subsets, builds (with the subsets each preloads), metric fallbacks per family, the scripts it covers (`by_lang`: subsets a language needs; `system`: the reader's own families for
scripts no subset carries, such as ja, ko, zh-hans, zh-hant, ar, he, hi, th) and the reader's recommended ranges for size, leading and measure. `sets/<name>.gen.toml` is written by `scripts/subset-fonts`: the woff2 files with their unicode-ranges and preload flag, the measured metrics of each measured family (units per em, ascent, descent, line gap, x-height, average glyph width) and the numbers
of its fallback face. Fallbacks are measured against pinned Liberation Sans and Mono (metric-compatible with Arial and Courier New), so they reproduce on Linux CI. `sheets/text.css` is the core `text` sheet (moved from `crates/render/core-css/`, unchanged). `tokens.toml` is the token schema: each `--ty-*` variable, its profile path, its kind and the admin property that takes it. Shipped sets:
`writer` (Inter, Inter Display, JetBrains Mono) and `system` (no files). A set's files are written to the `install` folder its TOML names, for now the theme that ships them; a set the core serves itself comes with level 2 themes.

**Crate (`crates/typography`, no I/O, no user-facing text).** `build.rs` converts the TOML to JSON (the Worker links no TOML parser) and reads the core defaults out of the text sheet's `:root` block, failing the build if a value there stops having the shape the engine reads. Every set struct and the declaration refuse unknown keys. `resolve(declaration, lang, also, fonts_base, scope)` returns,
from one code path:
- `vars_css`: a `:root{}` block. For each token in the schema, the value is read from the profile by the schema's path and written only if it differs from the core's, so no variable name is spelled in code. Then, for each script the set has no subset for, a `:lang()` rule that puts the reader's own fonts for it into the text and heading stacks, after the set's web fonts. Goes after the core sheets
  and before the theme's CSS.
- `faces_css`: minified `@font-face` rules; `swap` for preloaded faces, `optional` for the rest; then each family's metric fallback (text, display, mono).
- `preload`: file URLs by rule, from the set's data: the preloaded latin faces, then the preloaded faces of the subsets each page language needs (the page's own first, then those of the other languages a list shows).
- `profile`: plain data (families, size ramp, leading, measure, tracking, weights, faces, metrics by family, per-script system fonts), serialised to JSON for the editor.
- `findings`: the readability floor.

Language tags are normalised first (`vi-VN` is `vi`; `zh`, `zh-CN` are `zh-hans`; `zh-TW`, `zh-HK`, `zh-Hant` are `zh-hant`). `Scope::All` declares every subset (a theme's CSS is one string for every page; the browser fetches only the files a page's characters need); `Scope::Langs` narrows it for the preview and the specimen.

**Body size.** One model for the core and for overrides: `min_px` up to a viewport width `min_at`, a straight ramp to `max_px` at `max_at`, then flat. The core's clamp in `text.css` is read into the same four numbers (17 px at 400, 19 px at about 844), so `profile.size.px_at(width)` is what the reader gets at any width; a test evaluates the emitted CSS at 375, 768 and 1440 px and compares.

**Theme levels.** A theme declares `[typography]` in `theme.toml`. Level 0 (`level0 = 1`, required once any value is declared; declaring nothing is allowed and warns per missing value): the theme styles itself and declares `font`, `size` (`[min, max]` px, optionally `size_ramp = [min_at, max_at]`), `leading` and `measure` (em; 32 is about 66 characters) so the editor matches it; missing values
take the core default and a finding. Level 1 (`engine = 1`, `font_set`): the engine writes variables and faces; `size`, `size_ramp`, `leading`, `measure`, `track`, `h2_track`, `h3_track`, `strong` and `head` override the set. Level 2 will add a core-served font set, level 3 the reading-layout sheet. Refused, with a keyed error: `engine = 0`, an `engine` newer than the core's, an unknown `level0`,
both keys, `font_set` without `engine`, `font` at level 1, a level 0 key it does not read, a size that cannot be drawn, and any unknown key.

**Element keys.** A style may also set a few elements beyond the body; each becomes a `--ty-*` variable the text sheet reads (its defaults change nothing): `h2_size` (a factor of the body size), `h3_*`, `quote_*` (size in px `[min, max]` over `quote_size_ramp`), `caption_font`, and `caption_style`/`quote_style`/`h3_style` (`normal` or `italic`).
Fonts are `text` or `head`, and for the caption also `label` (the set's label stack; a set without one refuses it). A value out of range is a keyed error naming the key; level 0 does not read them.

**Readability floor and errors.** Findings are warnings with a fix, never refusals: body size under 16 px or outside the set's range, leading outside 1.5-1.9, measure outside 45-80 characters (measure divided by the text family's measured average glyph width), a subset the page language needs that the set does not carry, a shipped family (text, display or mono) with no metric fallback, a level 0
theme missing its four values. A finding is `{code, params}` and an error a key with values; their words are locale keys, `typography.finding.<code>.what` and `.fix` and `typography.error.*`, in every language.

`blog theme check` prints the size, leading and measure findings as `theme.readability` warnings, once for the theme's own `[typography]` and once for each `[typography.styles.<option>.<value>]` (`render::convert::typography_floor`), so a style cannot go under the floor the theme meets; the warning names the table to edit.
Contrast, light and dark, per style is `theme.contrast` and `theme.style_contrast`.

**At build time, not in the Worker.** The engine never links into the Worker wasm (it was +45 KB gzip when it did). `plumblog_render::convert::file("theme.toml", ..)` (feature `toml`, host only) runs it: a theme with `[typography] engine = 1` and a `font_set` writes `faces_css`, `vars_css`, `preload` and `preload_by_lang` into the `[fonts]` table of its `theme.toml.json` (`{{fonts}}` stands for
the font folder in the rules; the preload lists are `assets/` paths like a hand-written `[fonts]`). `blog theme check` and `push` convert, and so does the Worker's build script for the bundled Spring; a refused declaration fails there with its key and values. The renderer reads those like any `[fonts]`: faces where `faces.css` stood, the variable block between the core sheets and `style.css`, the
preload lists per page language as before. A theme without it keeps `[fonts]` and its own `faces.css`; level 0 writes no fonts and so no output. `blog theme check` expects the set's font files in `assets/fonts`. A theme must use the variables per element (`var(--ty-font)`, `var(--ty-head-font)`, `var(--ty-mono)`), never copy them into a page-level alias, so the `:lang()` stacks reach a `lang="ja"`
title inside an English list. The fallback faces cover the set's ranges plus its `symbols` (arrows, math, shapes: glyphs Inter has but its subsets leave out), so the chrome's arrows stay in the matched fallback; `crates/render/tests/fallback_coverage.rs` fails if a character in Spring's templates, CSS or en/vi/es text falls outside. The admin takes the writer set's rules from
`typography/generated/writer-faces.css`, generated by the crate (a test fails when it is stale).

**A style with its own type.** A theme whose styles differ in type (Spring's Book is a serif page, Magazine a display face over a serif) declares one `[typography.styles.<option>.<value>]` table per such choice, for example `[typography.styles.style.book]`. It holds the `[typography]` keys that differ (`font_set`, `size`, `leading`, `measure`, tracks, weights); the rest comes from the theme's own
table, and a refused value fails the build like any other. The converter writes `fonts.by_style["<option>:<value>"]` with that declaration's `faces_css`, a *whole* variable block (every token, so it overrides the theme's whatever the theme set, and its per-script `:lang()` rules) and its preload lists. While a site has that choice picked the renderer puts that block in place of the theme's faces
and appends the variables after the theme's; a choice with no table, and a theme with none, render byte-identically to before (`crates/render/tests/style_fonts.rs`). A style's set must name the same scripts as the theme's, because the theme's per-script rules stay under it. Only one option can carry style tables (the renderer takes the type of the first option that has one); `blog theme push` and
`blog theme check` refuse a table for a choice the theme does not offer, tables under two options, tables on a theme that does not run the engine, and a style's font files missing from `assets/fonts`, each in the owner's language. Decision `2026-12-10-type-per-style`.
A style's `faces_css` stores a font rule it shares with the theme's as `/*f<n>*/` and one two styles share as `/*p<n>*/` (`fonts.faces_pool`); the loader puts them back (`face_pool.rs`), byte-identical (`tests/face_pool.rs`); such a document carries `api` 3, so an older Worker refuses it at install. Decision `2026-12-15-font-rule-pool`.

**A toggle that swaps the font set.** `[typography.styles.<toggle>.true]` (Spring's `system_fonts`) names a set; the converter writes only that set's font tokens as `fonts.by_style["+<toggle>:true"]` (no faces, no preloads), and while the toggle is on the renderer drops the style's font rules and preloads and appends those tokens after its variables (size, leading and measure stay).
The editor follows the toggle: `Theme::editor_css` reads the look's key (`style+toggle:true`), whose sheet is the style's variables with the toggle's font tokens after them and no font rules.
`blog theme check` refuses a toggle table for an option that is not a toggle. Spring's numbers per style, generated: `typography/generated/spring-type.txt`.

**Admin (editor).** The editor's writing column reads the same `--ty-*` variables as the reader (`web/admin/css/pages/editor.css`: font, size, leading, measure, tracking, heading and strong weights, the mono face). The admin's stylesheet holds the defaults under those names: its own type (Inter, 64ch), what the editor shows for a theme with no `[typography]` or one pushed by an older `blog`. The
route starts a stylesheet link to `/admin/editor-type.css` at every editor open (in-app or page load; its URL is new each time, so a theme switch shows at the next open), beside the post, and the frame waits for it (3 s at most). The Worker never sends a theme's CSS on: `editor_css::sanitize` (crates/render) parses the manifest's inline `editor_css` and engine font rules (never a theme file) and
writes back only `--ty-*` variables in `:root` or `:lang()` rules (at most 64 selectors; each value against its own grammar and range, no `/`, so no comment) and `@font-face` rules (names from a charset, `.woff2` files of the theme's own `assets/fonts/` folder, `font-display: optional` always); everything else is dropped. The writer set's faces are the admin's own, so Spring's sheet is variables
only. The editor, title and column carry the post's `lang`, so the script's own fonts apply. The shell has no theme CSS.

**Budgets.** Keys `typography-sheet-<name>` (raw bytes of a sheet; text 7,900 B base, measured 7,851) and `typography-set-<name>` (total woff2 bytes of a set; writer 287,000 B base, measured 286,372), checked by `crates/typography/tests/budgets.rs`, which asks `scripts/budget` for the cap; growth goes in `budgets/`.

**The editor follows the picked style.** `/admin/editor-type.css` is built for the theme as the site configured it (`pages::editor_type_css`: the stored options, as a reader page gets them).
A style with its own `[typography.styles...]` table gives the writing column its type (`fonts.by_style[<option>:<value>]` carries `vars_css` and `editor_baked`, `Theme::editor_css` picks it), so Book's writer sees the serif, and Writer gets the theme's own again.
The sheet's ETag is its bytes, so a style switch shows at the next open.

**Editor parity is tested in a browser.** `tools/worker-test/type-parity.test.mjs` opens the specimen's text in the real admin and on the reader's page, for each Spring style with the switch off and on, at 375, 768 and 1440. It compares the computed family, weight, size and line height of p, h1 to h3, quote, list item, code and caption, and a paragraph's width.
Nothing is exempt: a style's chapter title, h3 look, pull quote and caption font are the element keys above, written as `--ty-*` variables that both the reader's text sheet and the editor read, so a difference fails the test.
