# Shape redirects are edge-cached only when the target exists

Date: 2026-12-06. Issue #269.

A 301 decided from the URL's shape (a trailing slash, `/tag/<any>/page/1`, `/en/<any>`) was kept
in the Cache API under the versioned page key, so every random URL of that shape added one
entry, unbounded.

Rule: the Worker answers every shape redirect, and keeps it in the Cache API only when its
target renders a 200 page (a post, an existing tag or series, a real page number). The check is
one render of the target, paid on the miss only; hits cost nothing. A random URL's target is a 404,
so it is answered and never kept: the cache is bounded by real content. Dropping the cache for
all of them was rejected: sites moved from WordPress get most old inbound links with a trailing
slash, and every such hit would cost D1 reads, an R2 GET and a wasm run. The favicon's fixed 302
is kept as before; stored `redirects` rows are never kept. Status codes, targets and browser
`Cache-Control` are unchanged.

Real cost: a shape redirect is not decided for free. The Worker has already read the content
version, settings and theme options before it returns one, and on a miss it renders the target once
more to check it; for a random URL that render is a 404 and is thrown away. A hit costs nothing.
