# Core reader stylesheets, opt-in, motion first

Date: 2026-12-07. Status: accepted.

Every theme needs the same few rules (motion timings, reduced motion, the page cross-fade) and
each copy drifts. The core now ships them as sheets a theme names in `theme.toml`
(`core_css = ["motion"]`).

- Inlined, minified, between the color tokens and `style.css`. A linked `/core/motion.<hash>.css`
  was rejected: one more render-blocking request, paid in mobile LCP. Inlined, the sheet needs no
  cache rule of its own: it is part of the page, whose ETag already covers the engine version.
- Added when the theme loads, so a pushed theme carries only the name and gets the sheet of the
  core that serves it. An older core ignores the key.
- Opt-in: a theme that does not ask gets the same CSS as before, so no existing theme changes
  under its owner. An unknown name is skipped and logged, so a theme written for
  a later core still loads; `blog theme check` refuses it. A theme that needs a sheet raises
  `api.min`.
