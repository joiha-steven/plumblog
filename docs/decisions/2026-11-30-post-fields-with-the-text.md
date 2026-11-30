# Post fields travel with the text

Tags, series, cover image and excerpt, set in the editor's settings panel, are saved by the same
rule as the title and body: kept in the local draft first (only the fields changed against the
server copy, `Draft.meta`), sent by autosave for a draft and by Update for a live post, and
compared with the text wherever the editor asks "does the server hold exactly this?" (dropping
the draft, a stale version, our own lost save).

Why not save them at once with their own request: a second writer of the same post would need its
own version handling, and a live post would change on the site before Update, unlike its text.

Only the fields the writer changed are sent; the server keeps a written excerpt across new
bodies (`excerpt_auto`), so an unchanged one is never resent. Tags compare as a set (the server
keeps them sorted).
