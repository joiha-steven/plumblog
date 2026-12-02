# Spring draws alert callouts with their own color tokens

The renderer has emitted `div.callout[data-kind]` since GitHub alerts were added, and left the
label to the theme; spring had no rule, so an alert read as a bare paragraph.

- Five tokens `callout-<kind>` in both modes, not the syntax colors: alerts and code mean
  different things, and caution needs a red the palette did not have. `blog theme check` holds
  them to 4.5:1 on `surface`, where the label is drawn.
- The label comes from the theme locale (`callout.<kind>`), handed to CSS as custom properties
  in a small `<style>` in the post's head, only when the post has an alert. CSS cannot read the
  locale, and the renderer stays theme-neutral. The labels go through the `css_string` filter, since HTML
  escaping inside `<style>` shows the entities (`Q&amp;A`) and a backslash would break the string.
- A bar and a label on the plain surface, no tint: the surface is already checked for every
  token, so contrast holds in both modes without new pairs.
