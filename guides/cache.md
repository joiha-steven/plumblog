# Cache

Never clear a cache: there is no purge command or button, on purpose. Every page, feed, sitemap,
search result and public image is kept under the site's content version and the deployed version;
any change readers can see (post, tag, series, setting, option, redirect, comment, image) moves it,
so the next request is built fresh. If a page looks stale, reload with the network tab open
first (browsers and extensions keep copies), then look at the headers:

```sh
curl -sI "$ORIGIN/some-post" | grep -iE 'x-plumblog-(cache|version)|etag|cache-control'
```

- `x-plumblog-cache`: `hit` (edge copy), `store` (R2 copy), `miss` (rendered now and kept),
  `bypass` (rendered fresh, not kept: 404, uncached redirect, search, failed cache read).
  A failed R2 copy logs `pages.store_failed`; see `blog guide troubleshoot`.
- `x-plumblog-version`: the deployed version; right after a deploy readers may see the old one for
  a minute.
- `etag`: make the change, fetch again: it must differ. If not, the change is not public (draft,
  scheduled, unsaved): check the post's status and date, `blog guide write`.

Drafts, scheduled and trashed posts, and images used only by them, are visible only signed in.
Do not work around the cache with query strings. If a published change is still missing after a
minute, report the URL, both `etag` values and `x-plumblog-version` to the owner.
