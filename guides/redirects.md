# Redirects

Keep a moved blog's old links working: one redirect row per old path, added with an owner token.

A renamed post keeps its old URL by itself; redirects are for paths plumblog never had, such as
another blog engine's. Conventions are in `blog guide write`; every field is in `blog guide api`.

```sh
blog guide api
```

`PUT /api/v1/redirects` `{"from": "/2019/05/old-slug/", "to": "/old-slug"}` for each post whose old
path differs from `/<slug>`. A trailing slash or a query string needs no row of its own. A whole
old folder takes one rule (at most 50; it answers only where no page or exact row does):
`{"from": "/category/*", "to": "/tag/*"}` keeps the rest (`/category/news` -> `/tag/news`), `"to":
"/"` sends the folder to one page. From WordPress also add `/feed` -> `/feed.xml`, and every old
image URL (`/wp-content/uploads/...`, sizes too) -> its `src`, one exact row each (media paths carry
ids, so no folder rule fits), or image search traffic is lost. `?p=123` links cannot be kept: a
redirect matches the path only.

`GET /api/v1/redirects` lists the rows (paged; folder rules in `folders` on the first page);
`DELETE /api/v1/redirects?from=<path>` removes one.
Refused: a `from` with `?` or `#` (`redirect.from_invalid`), a `from` where a published post lives
(`redirect.from_live`), a target that leads back to its `from` through any mix of exact rows and folder rules, or
into another folder rule (`redirect.loop`), and a 51st folder rule (409 `redirect.limit_reached`).
