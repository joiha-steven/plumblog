# Cache

You never need to clear a cache. Every page, feed, sitemap, search result and public image is kept
under the site's content version and the deployed version, and any change that readers can see
(post, tag, series, setting, theme or plugin option, redirect, comment, image) moves that version:
the next request is built fresh. There is no purge command and no button, on purpose.

When a page looks stale, check in this order. Reload with the network tab open first: browsers and
extensions keep their own copies.

```sh
curl -sI "$ORIGIN/some-post" | grep -iE 'x-plumblog-(cache|version)|etag|cache-control|age'
```

- `x-plumblog-cache`: `hit` (edge copy), `store` (copy from R2), `miss` (rendered now and kept).
  `bypass` means rendered fresh and not kept: a 404 or other no-store page, a redirect that is not
  kept (a respelled URL, a target that does not exist, one asked with a query string), a search
  without a kept copy, a failed cache lookup (a console warning only) or an incomplete page after
  a failed read. A failed R2 copy is `miss` and logs `pages.store_failed` (system log). Repeated
  `bypass` on a normal page: read the Worker's console log in Cloudflare.
- `x-plumblog-version`: the deployed version. After a deploy, readers may still reach the old one
  for a minute; the same URL later must show the new one.
- `etag`: starts `W/"<content version>...`. Make the change, fetch again: it must differ. If it
  does not, the change did not reach readers (a draft, a scheduled post, an unsaved edit): check
  the post's status and date, `blog guide write`.
- A page the owner sees but readers do not: drafts, scheduled and trashed posts are visible only
  signed in. Images follow the post: an image used only by a draft is a 404 for readers.

To read the system log for `pages.store_failed` and other errors:

```sh
blog guide troubleshoot
```

Never work around the cache by adding query strings to links, or by editing files by hand. If a
published change is still missing after a minute, report it: URL, the two `etag` values and
`x-plumblog-version`, so the owner can send them to the plumblog project.
