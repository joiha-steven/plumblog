# Typography engine: one source for reader, editor and theme check

Date: 2026-12-09. Section: docs/ARCHITECTURE.md, Typography engine. Issue #610, step 1.

**Decision.** Typography is data (`typography/`: font sets, the core `text` sheet, the token schema) plus a no-I/O crate (`crates/typography`) that turns a theme's `[typography]` declaration and the page language into the CSS variable block, the `@font-face` rules and preloads, a profile for the admin editor and readability findings. Themes opt in by level and are never forced: level 0 declares four values, level 1 names a font set and overrides it.

**Why.** The editor copied Spring's look by hand (`web/admin/css/tokens.css`), so with any other theme the writing column would lie. The reader's fonts, sizes and tracking lived in three places (faces.css, theme.toml preloads, style.css). One engine means the editor, the reader and the check cannot disagree, and a new theme gets good type by naming a set.

**Choices.**
- Sets are TOML written by hand plus a generated `.gen.toml`; `build.rs` converts both to JSON, so the Worker links no TOML parser. `scripts/subset-fonts` reads the set through `cargo run --example set_json` (Python 3.9 has no TOML parser) and writes woff2 files and the gen file; it no longer writes CSS.
- The variable block leaves out values equal to the text sheet's defaults, so the reader gains no bytes for agreeing with them.
- `faces_css` takes a scope. The Worker passes `All`: a theme's CSS is one cached string for all pages, and unicode-range already keeps the browser from fetching what a page does not use.
- Findings are data in this step; `blog theme check` prints them in a later PR. Contrast needs the theme's colors and waits for it.
- A set's files stay in the theme that ships them (`install` in the set's TOML) until level 2 lets the core serve a set.
- Budgets per sheet and per set are `typography-sheet-<name>` and `typography-set-<name>` in `budgets/`, bases measured on 2026-12-09.

**Proof.** A test shows the engine reproduces Spring's minified `faces.css` byte for byte and its preload lists for every preloaded language, so moving Spring onto it changes no visible byte of the font rules. The writer woff2 files are unchanged (a rerun of the script gives the same glyph data; only the font header's timestamp differs, so the committed files were kept).

**Rejected.** Emitting CSS per page language (breaks the per-theme CSS cache); a TOML parser in the Worker (51 KB gzip); keeping the editor's copy of the tokens (the whole problem).
