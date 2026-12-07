# The admin keeps its own motion tokens, held to the core values

Date: 2026-12-08. Status: accepted.

- The admin does not load the reader's `motion` sheet: its tokens stay in `web/admin/css/tokens.css`
  with the rest of its values. `scripts/check-motion` compares the shared names with
  `crates/render/core-css/motion.css`, and allows a literal time or easing nowhere else in the admin.
- `--dur*`, `--ease*`, `--lift`, `--sink` and `--squeeze` are declared only in `tokens.css`, so no
  page file overrides a shared value unseen. The reduced-motion rule may still the movements.
- Reduced motion is `none`, not a very short duration, as on the reader. So admin code must never
  wait for `transitionend` or `animationend`: neither fires.
