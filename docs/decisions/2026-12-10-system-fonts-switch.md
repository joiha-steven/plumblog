# System fonts: one switch for every style

Status: Accepted

Spring gets a `system_fonts` toggle (Look group, off by default). On: the page uses the reader's own fonts (the engine's `system` set: no font files, nothing preloaded) and the style's sizes, leading and measure stay.

- **Why a toggle, not a font picker.** The owner asked for "an optional system fonts switch for every style" (#610); a toggle keeps one standard per style and costs nothing when off.
- **How.** `[typography.styles.system_fonts.true]` in `theme.toml` names the set; the converter stores only its font tokens (a few hundred bytes, no combination per style), the renderer drops the style's font rules and preloads and lays the tokens after its variables. `blog theme check` refuses one for an option that is not a toggle. A theme.json at the 256 KB cap cannot afford a stored copy of each style's type per toggle (that was 16 KB).
- **Rejected: a style named "system".** It would lose the sizes of Book and drop the choice of style.
