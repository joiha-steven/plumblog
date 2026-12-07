# Motion literals are checked, strictest for the bundled themes

Date: 2026-12-08. Status: accepted.

The core `motion` sheet only keeps one feel if themes use its tokens, and a typed `200ms` looks
right in review.

- `blog theme check`: a literal time or easing in theme CSS is an error for a theme that uses the
  `motion` sheet (it asked for one motion system) and a warning for any other (good practice, not
  a breakage). Redeclaring `--dur*`, `--ease*` or `--state` is a deliberate override and passes.
- Any other custom property holding a time or easing (`--fast: .3s`) is flagged, on purpose:
  otherwise a literal only has to move into a variable to get past the rule.
- A time of 1ms or less is no motion (the `.01ms` of a common reduced-motion reset).
- `scripts/check-motion` (repo gate): the themes in `themes/` may not redeclare those,
  `--lift`, `--sink`, `--zoom` or `@keyframes rise`. Plugins keep `var()` fallbacks, as a theme may lack the sheet.
- Both read `tools/motion-cases.txt`, so they cannot drift.
