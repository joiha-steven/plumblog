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

Why a mismatch means written: it is the safe side. Read as written, an automatic excerpt only
stops following the body until the writer clears the field. Read as automatic, a writer's own
text would be overwritten by the next save, and that text is gone. Known drift: an excerpt cut by
an older renderer (e.g. one that kept `==x==` highlight marks the current one strips) no longer
equals today's automatic excerpt, so it is marked written and then stays put; clearing the field
makes it automatic again (the help line says so).

Why not treat old rows as automatic: every hand-written excerpt would still be wiped by the next
autosave. Why not infer on every update: it renders the old Markdown a second time on each save,
on the Workers Free CPU budget.

The single-post read the editor opens a post with (`GET /api/v1/posts/{id}`) never answers an
unknown: it decides a NULL row by the same rule and writes the decision back by the CLI's
compare-and-set (`PostStore::decide_excerpt_auto`: still that version and NULL; no version bump,
so an open editor sees no conflict; a lost or failed write is logged and the row is decided again
later). Before, NULL read as written, so an automatic excerpt showed in the editor as the
writer's text and the next Update could freeze it. The cost is one render and one write per
undecided post, once, on a request that already reads the whole post. Lists (`GET
/api/v1/posts`, the MCP list) still answer `false` for an undecided row: rendering Markdown per
row would spend the Workers Free CPU budget (10 ms) on every page, and nothing edits from a list.
