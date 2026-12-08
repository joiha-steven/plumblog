# Stopping a plugin keeps its roll-back target

Date: 2026-12-09. Follows `2026-12-09-plugin-install`.

Stopping a plugin (`PUT /api/v1/packages/plugins/active` `{id, off: true}`) used to turn the active
row into `previous` and the old `previous` into `installed`. With 1.1.0 active and 1.0.0 previous,
a stop lost 1.0.0 as the roll-back target, and using 1.1.0 again then left no `previous` row.

Now a stop keeps the `previous` row and the active one becomes `installed` (or `previous` when the
id has none, so a single version is still one `use` away). Activating demotes the `previous` row
only when an active row takes its place. So stop then use 1.1.0 again gives back active 1.1.0 and
previous 1.0.0, and rolling back to 1.0.0 after a stop still works. No schema change: 0038's one
active and one previous row per id still hold; each guard is one more indexed lookup by id.
