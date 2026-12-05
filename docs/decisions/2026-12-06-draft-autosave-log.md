# A draft autosave writes no system log row (2026-12-06)

Issue #251: the editor saves a draft every few seconds, and each save wrote a `post.update`
system log row (5 D1 rows of 33). Under Free D1's 100,000 rows a day that is the cheapest cut.

## Rule

A `post.update` row is skipped only when all hold: the request is a browser session, the user is
the post's own author, the post was a draft and is still a draft. Everything else is logged:
going live, edits to a live post, unpublishing, and any save through an API token or MCP or by
another user (`post.edit_any`), so an agent changing someone's draft leaves a trace. The word
goal alone follows the same rule. Creating a post is always logged.

## Why not log less everywhere

The log is the audit trail of who changed what; a token or another user changing a draft is
exactly what the owner wants to see. A session editing its own draft is the author typing, which
the post's revisions already record.

## Measured

Draft autosave (3 tags, 3 images, text only): 33 -> 19 rows, with this rule and the media change
(only dropped media links are deleted, only missing ones inserted). Test:
`tools/worker-test/autosave-rows.test.mjs`.
