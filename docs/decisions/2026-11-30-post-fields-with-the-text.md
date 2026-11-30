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

Tag names come with the post (`tag_names` on every whole-post answer, in `tags` order) so the
panel's chips are named on their first paint. Asking one tag at a time drew chips before their
names: when the names came the "Add a tag" input moved and the row could wrap, a layout shift
(measured on #244: input 26 px right and 56 px down, panel 56 px taller). The names cost no extra
D1 statement: the single-post read gains one subquery of `id US name` pairs (each tag by primary
key; pairs, so `group_concat` order cannot mismatch ids and names). Lists do not carry them. An id
no server copy named still reads alone, with the row held hidden until all settle; that row can
still grow when shown.
