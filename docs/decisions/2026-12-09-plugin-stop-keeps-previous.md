# Stopping a plugin keeps its roll-back target

Date: 2026-12-09. Follows `2026-12-09-plugin-install`. Migration 0040.
Superseded in part by `2026-12-14-plugin-off-always-works.md`: a stop of a plugin with a running background part stands when its redeploy fails (it used to put the version back).

**Rule.** Rolling back a plugin goes to the version that ran last, whether or not the owner
stopped using the plugin in between.

- Stop (`PUT /api/v1/packages/plugins/active` `{id, off: true}`): the active row becomes
  `installed` with `stopped = 1`; the `previous` row stays. A repeat stop matches no row and
  leaves `content_version` alone.
- Activate `{id, version}`: the version that ran last (the active row, or else the stopped row
  when it is another version) becomes `previous` and the old previous becomes `installed`; with
  neither, the previous row stays. The target becomes `active` and every flag of the id clears.
- So with 1.1 active and 1.0 previous: stop, then use 1.2 gives previous 1.1; stop, then use
  1.1 again gives back active 1.1 and previous 1.0; stop, then roll back to 1.0 gives previous 1.1.

**Why a column.** The old rows could not say which installed version had last run: a stop
lost it (the first fix kept 1.0 as previous, so after stop and use 1.2 a roll-back went to 1.0,
a version the owner had already moved past). A new status would mean rebuilding the table for
0033's CHECK; `stopped` is a column added with a constant default (no row rewritten) and a
partial unique index, at most one stopped row per id. It is set only while none of the id is
active. Themes never set it: a theme cannot be stopped, only replaced. No trigger reads
`packages` (0039's triggers are on content tables and `site`), so the flag never bumps
`content_version`; the activation batch does, only when the active set changes.
