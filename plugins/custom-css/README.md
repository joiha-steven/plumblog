# custom-css

The owner's own CSS on every reader page, after the theme's and other plugins' CSS.

- **Slot:** `head`, as one `<style>` element after the theme's.
- **Option:** `css` (`long_text`, `format = "css"`, up to 65,536 characters). Any `</style` in it, in any case, is written `<\/style`, so the value cannot end the element; nothing else is changed.
- **Never in the admin:** the admin shows the value only as text in its field. The draft preview keeps this CSS, so it shows the published look.
- **Off or empty:** nothing is added; the page is byte for byte the same.
- **Undo a mistake:** clear the field or switch the plugin off in Settings > Plugins.
