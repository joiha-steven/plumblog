# Live search in the editor preview (issue #635)

Context: Spring's live search is a `fetch` of `/search`. The editor's preview frame is sandboxed
without `allow-same-origin`, so it has an opaque origin and sends `Origin: null`. `/search`
answered no `Access-Control-Allow-Origin`, so the browser hid every answer: search showed nothing
in the preview. Readers were not affected (same origin).

- **Chosen: `Access-Control-Allow-Origin: *` for a `GET` or `HEAD` of `/search` and
  `/<lang>/search` whose `Origin` is exactly `null`.** Other methods and paths (`/admin/search`,
  a post slugged `search`, `/api/...`) get nothing. Added in `entry.mjs`'s outgoing copy,
  after the edge-cache `put`, so no stored copy carries it and reader answers are byte-identical.
  Any other `Origin` (or none) gets no CORS header, as before. A request with a cookie gets it too:
  a browser never reads a `*` answer with credentials, and the answer is the same public page.
- **Why `*` is safe here.** The answer is public, anonymous reader content: the route is cached
  per query for everyone, no draft or private post is ever in it, and a browser refuses to read a `*`
  answer with credentials anyway. Any site could already fetch the same page with a server or a plain link;
  `*` only lets another page's script read it. `Origin: null` also comes from `file:` pages and
  other sandboxed frames; they read public search results, nothing more.
- **No `Vary: Origin`.** Search answers carry `Cache-Control: public, max-age=0, must-revalidate, s-maxage=86400` and
  no `ETag`/`Last-Modified` (seen in search-cache.test.mjs): a browser copy is stale at once and
  cannot be revalidated, so every fetch goes to the network and a reader's header-less copy is
  never reused for the preview; the edge cache is not split (one entry per query).
- **Rejected: a same-origin proxy path for the preview.** It needs a second route, the theme
  would have to know the preview URL, and the parity of "the published page" would be lost.
- **Rejected: `*` for all origins.** No reason; the preview is the only caller that needs it.
