# Reader redirects are not kept in the edge cache

Date: 2026-12-06. Issue #269.

A 301 decided from the URL's shape (a trailing slash, `/tag/<any>/page/1`, `/en/<any>`) was kept
in the Cache API under the versioned page key, so every random URL of that shape added one
entry. Now the Worker answers every `Outcome::Redirect` and `Outcome::Stored` without storing it;
only the favicon's 302 (one fixed URL) is kept. Status codes, targets and the browser
`Cache-Control` are unchanged. Answering costs a parse (or one redirects-table read), no render.
