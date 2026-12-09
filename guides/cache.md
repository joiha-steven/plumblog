# Cache

Never clear a cache: there is no purge command or button. Every page, feed and public image is
kept under the site's content version and the deployed version, and any change readers can see
moves them, so the next request is built fresh. A page that looks stale: reload with the network
tab open first (browsers keep copies), then look at the headers:

```sh
curl -sI "$ORIGIN/some-post" | grep -iE 'x-plumblog-(cache|version)|etag'
```

- `x-plumblog-cache`: `hit`, `store` (R2 copy), `miss` (rendered now and kept), `bypass` (rendered,
  not kept: 404, uncached redirect, search). A failed copy is logged (`pages.store_failed`):

```sh
blog guide troubleshoot
```

- `etag`: make the change, fetch again: it must differ. If not, the change is not public (draft,
  scheduled, unsaved): check status and date, `blog guide write`.

Still missing after a minute: report the URL, both `etag` values and `x-plumblog-version`.
