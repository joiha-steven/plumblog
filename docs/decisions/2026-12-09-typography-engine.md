# Typography engine: one source for reader, editor and theme check

Date: 2026-12-09. Section: docs/ARCHITECTURE.md, Typography engine. Issue #610, step 1.

**Decision.** Typography is data (`typography/`: font sets, the core `text` sheet, the token schema) plus a no-I/O crate (`crates/typography`) that turns a theme's `[typography]` declaration and the page language into the CSS variable block, the `@font-face` rules and preloads, a profile for the admin editor and readability findings. Themes opt in by level and are never forced: level 0 declares four values, level 1 names a font set and overrides it.

**Why.** The editor copied Spring's look by hand (`web/admin/css/tokens.css`), so with any other theme the writing column would lie. The reader's fonts, sizes and tracking lived in three places (faces.css, theme.toml preloads, style.css). One engine means the editor, the reader and the check cannot disagree, and a new theme gets good type by naming a set.

**Choices.**
- Sets are TOML written by hand plus a generated `.gen.toml`; `build.rs` converts both to JSON, so the Worker links no TOML parser. `scripts/subset-fonts` reads the set through `cargo run --example set_json` (Python 3.9 has no TOML parser) and writes woff2 files and the gen file; it no longer writes CSS.
- The variable block leaves out values equal to the text sheet's defaults, so the reader gains no bytes for agreeing with them.
- `faces_css` takes a scope. The Worker passes `All`: a theme's CSS is one cached string for all pages, and unicode-range already keeps the browser from fetching what a page does not use.
- Derive, never copy: the core defaults come from `text.css` at build time (the build fails if the sheet's shape changes); `vars_css` walks the token schema; preloads follow a rule over the set's data (builds list the subsets they preload) instead of a second hand list; the admin map is generated.
- One size model: a ramp (min and max px, the viewports where they are reached), the same for the core's clamp and for overrides. The first draft assumed a straight line from 375 to 1440 px, which gave 17.7 px at 768 where the reader has 18.7; a test now evaluates the CSS and the profile at 375, 768 and 1440 px and compares.
- Strict input: every set struct and the declaration refuse unknown keys; mixed levels, `engine = 0`, `font` at level 1 and similar are errors with locale keys. Level 0 has its own version (`level0 = 1`), required as soon as a value is declared; an empty declaration is "nothing".
- No user-facing English in the crate: findings are `{code, params}`, errors are keys; the words live in all seven locale files.
- Metric fallbacks are per family: text, display (opsz 32) and mono each have their own; the floor names every shipped family without one and measured against pinned Liberation fonts (metric-compatible with Arial and Courier New; numbers for Inter are identical to the Arial run), so they reproduce on Linux CI. The display and mono fallbacks are new: the stacks now name them (Inter-Display-fallback comes right after Inter Display, so a late display face shows resized Arial, not Inter). `--ty-head-font` and `--ty-mono` therefore change for Spring in the move, and only for the moments before a face arrives.
- Scripts no subset carries (ja, ko, zh-hans, zh-hant, ar, he, hi, th) are data in the set and reach the CSS: `:lang()` rules put the reader's own fonts for the script after the set's web fonts (web fonts first so Latin letters stay in the set's font; they have no glyphs for the script, so those fall to the system fonts). The rules add bytes to every theme that uses the engine (measured in the Spring move); language tags are normalised before lookup.
- A theme with no `[typography]` gets one finding ("not declared; the editor uses the core defaults"); per-value findings only when it declares some of the four but not all.
- System fonts for a script go after the web font and before the metric-fallback faces: a local Arial has Arabic and Hebrew glyphs and would otherwise shadow the script's own font. Axis names in a build are a closed list (wght, wdth, opsz, ital, slnt).
- For 1b: Spring's `--font` and `--display` must not be page-level aliases on `:root` (a `lang="ja"` title inside an English list would miss the `:lang()` stacks); the stacks have to apply per element.
- Findings are data in this step; `blog theme check` prints them in a later PR. Contrast needs the theme's colors and waits for it.
- A set's files stay in the theme that ships them (`install` in the set's TOML) until level 2 lets the core serve a set.
- Budgets per sheet and per set are `typography-sheet-<name>` and `typography-set-<name>` in `budgets/`, bases measured on 2026-12-09.

**Proof.** A test shows the engine reproduces Spring's minified `faces.css` byte for byte (the real faces and the Inter fallback; the mono fallback is added) and golden tests pin the preload lists per language, equal to what Spring lists by hand today (the test reads Spring's `theme.toml` until the Spring move deletes those lists), so moving Spring onto it changes no font rule except that addition. The writer woff2 files are unchanged (a rerun of the script gives the same glyph data; only the font header's timestamp differs, so the committed files were kept).

**Rejected.** Emitting CSS per page language (breaks the per-theme CSS cache); a TOML parser in the Worker (51 KB gzip); keeping the editor's copy of the tokens (the whole problem).
