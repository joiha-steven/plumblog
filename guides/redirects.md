# Redirects

Keep a moved blog's old links working: one redirect row per old path, added with an owner token.

A renamed post keeps its old URL by itself; redirects are for paths plumblog never had, such as
another blog engine's. Conventions are in `blog guide write`; every field is in `blog guide api`.

```sh
blog guide api
```

`PUT /api/v1/redirects` `{"from": "/2019/05/old-slug/", "to": "/old-slug"}` for each post whose old
path differs from `/<slug>`. One row per path, no wildcards; a trailing slash or a query string
needs no row of its own. From WordPress also add `/feed` -> `/feed.xml`, `/category/<x>` ->
`/tag/<its slug>`, and every old image URL (`/wp-content/uploads/...`, sizes too) -> its `src`, or
image search traffic is lost. `?p=123` links cannot be kept: a redirect matches the path only.

`GET /api/v1/redirects` lists the rows (paged); `DELETE /api/v1/redirects?from=<path>` removes one.
Refused: a `from` with `?` or `#` (`redirect.from_invalid`), a `from` where a published post lives
(`redirect.from_live`), and a target that leads back to its `from` (`redirect.loop`).
