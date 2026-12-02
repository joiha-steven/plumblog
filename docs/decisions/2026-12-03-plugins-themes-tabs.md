# Plugins and Appearance: Installed and Settings tabs

The owner found the long plugin list with every plugin's options below it hard to read: a
plugin's switch and its options were a screen apart. Each of Settings > Appearance and Settings >
Plugins now has two tabs, Installed (the list, switches) and Settings (options).

- A tablist drawn with the existing segmented control (`.seg`), not a new component.
- The tab lives in the URL as `?tab=settings` and is pushed to history, so Back steps between
  tabs and a refresh keeps the tab. The router is untouched: it redraws on popstate and the
  screen reads the tab again.
- Both panels are filled at once. The screens already ask for both reads at boot, so this costs
  no request, and an unsaved edit survives a switch.

Stats: the bundled `stats` plugin only collects (Analytics parts 2 and 3); the read API and the
admin screen are part 4, not built. Its description now says so in plain words, so an owner who
turns it on knows why no numbers show yet.
