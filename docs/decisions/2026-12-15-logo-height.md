# The header logo's height is a Spring option in px

Status: Accepted

The owner asked to set the logo size in pixels: a script logo looked small at Spring's fixed 2rem.

- Spring option `logo_height`, a number 0 to 160 (px). 0, the default, keeps each style's own height, so a site that never touches it renders and costs exactly what it did. The option uses the existing number-option `css` sheet (`styles/logo.css`), so core gains nothing and no cap moves: the sheet ships only when a value is set, and the capped configurations never set one.
- Not core: how big a logo is drawn is theme layout (decision 2026-12-14-site-logo).
- Phones: under 36rem the height stops at 3.5rem (56 px) and `max-width:100%` with `object-fit:contain` shrinks a wide logo inside the row, so the tools never leave the screen at 375 px.
- No layout shift: the picture's recorded width and height still give its aspect ratio; the height is a fixed CSS value.
- Bad input (outside 0..160, a fraction, text) is refused by the number-option checks: the admin shows its plain message and a stored bad value falls back to 0 with one `option.invalid` log line.
