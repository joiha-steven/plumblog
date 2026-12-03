# Plugins and Appearance: Installed and Options tabs

The owner found the long plugin list with every plugin's options below it hard to read: a
plugin's switch and its options were a screen apart. Each of Settings > Appearance and Settings >
Plugins now has two tabs, Installed (the list, switches) and Options. Not "Settings": the
screen is already Settings, and Settings > Plugins > Settings read as a loop.

- A tablist drawn with the existing segmented control (`.seg`), not a new component.
- The tab lives in the URL as `?tab=options` so a refresh keeps it. A switch replaces the
  history entry instead of adding one: Back makes the router redraw the screen, which would drop
  unsaved option edits without a word (a single-page app gets no beforeunload). The router is
  untouched.
- Both panels are filled at once. The screens already ask for both reads at boot, so this costs
  no request, and an unsaved edit survives a switch.

Stats: the bundled `stats` plugin only collects (Analytics parts 2 and 3); the read API and the
admin screen are part 4, not built. Its description now says so in plain words, so an owner who
turns it on knows why no numbers show yet.
