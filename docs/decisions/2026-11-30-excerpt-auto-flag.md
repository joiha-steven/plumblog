# A post records whether its excerpt is written or automatic

An update that sent a new body without `excerpt` replaced a written excerpt with the automatic
one, and the editor's autosave always sends the body, so a written excerpt was lost on the next
save. The API also could not tell a written excerpt from an automatic one, so the editor could
not show the automatic one as a placeholder.

Posts now carry `excerpt_auto` (migration 0017): 1 automatic, 0 written, NULL not yet known.
A written excerpt survives body changes; `excerpt: ""` makes it automatic again. Rows from
before are decided by the CLI on every setup, deploy and restore (batches of 100 over a partial
index of NULL rows, compare-and-set on `version` and NULL, no version bump, silent when there
is nothing to do): written when the stored excerpt differs from the automatic excerpt of the
stored Markdown. An update to a NULL row decides it on the spot the same way.

Why not treat old rows as automatic: every hand-written excerpt would still be wiped by the next
autosave. Why not infer on every update: it renders the old Markdown a second time on each save,
on the Workers Free CPU budget.

A NULL row reads as `excerpt_auto: false` (written), the safe side: the admin then never shows
a written excerpt as a placeholder that a save would replace.
