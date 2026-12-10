# System fonts: one switch for every style

Status: Accepted

Spring gets a `system_fonts` toggle (Look group, off by default). On: the page uses the reader's own fonts (the engine's `system` set: no font files, nothing preloaded) and the style's sizes, leading and measure stay.

- **Why a toggle, not a font picker.** The owner asked for "an optional system fonts switch for every style" (#610); a toggle keeps one standard per style and costs nothing when off.
- **How.** `[typography.styles.system_fonts.true]` in `theme.toml` is laid over the theme and over each style: the converter writes `<style>+system_fonts:true` entries and the renderer picks one while the toggle is on. Any theme can use it with any toggle name; `blog theme check` refuses one for an option that is not a toggle.
- **Rejected: a style named "system".** It would lose the sizes of Book and drop the choice of style.
