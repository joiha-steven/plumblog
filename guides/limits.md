# Limits

Daily caps on API writes and uploads, and what a change of site languages costs in database rows.

The settings themselves (`write_daily_rows`, `upload_daily_bytes`) are in `blog guide site`; the
errors a cap answers with are in `blog guide troubleshoot`.

```sh
blog guide site
blog guide troubleshoot
```

## Daily caps

Both caps work on Cloudflare's Free plan. `write_daily_rows` keeps one user, whatever its number of
tokens, to about a quarter of the Free plan's 100 000 rows written a day; the owner's own signed-in
session has no daily cap (300 a minute still applies), and four or more users together still can use
it all. Lower them if a token might leak; raise `write_daily_rows` for a big import (`blog guide
import`). Anonymous searches are not limited per minute on the Free plan (issue #197). The owner
sets `upload_daily_bytes` in the admin (Settings > General, "Daily upload limit", in GB, counted in
1024s like every size the admin shows) and `media_file_max_bytes` next to it ("Largest file", in
MB); `GET /api/v1/media/usage` shows today's use and the largest file (`file_max_bytes`).

## Upload size on the Free plan

Keep what the Worker has to read (up to 20 MiB in one request) under 8 MB: API uploads, attached files (PDF, ZIP, video, text) and
photos while anonymity mode is on. Cloudflare gives a Free request little CPU, and under load stops a
large upload with a 503 error page (not JSON). Nothing is stored; wait a minute or send a smaller file.
Photos added in the admin (anonymity off) go to storage unread and have no such limit. A file over
20 MiB is sent in parts (`blog guide media-files`).

## Language changes

Adding or removing a site language (or switching `multilang`) rebuilds its post lists in the same
save. The Worker works out the most rows that could write (about 17 per post of an added language
at 3 tags per post, 5 per post of a dropped one) and refuses before writing when that passes what is
left of today: 429 `settings.languages_over_d1` (Free plan's 100 000) or `settings.languages_over_budget`
(a token's budget), with `estimated_rows`, `limit_rows`, `left_rows`. Retry after `resets_at`; without
it the change is bigger than a whole day (on the Free plan, about 5,200 posts in an added language), so
move the site to Workers Paid first.

Turning `multilang` off, or changing `site_lang` while it is off, is refused, 409
`settings.multilang_slug_clash`, while two live posts or pages of different groups share a slug, in
any language, or a live post has a reserved slug (`clashes`: pairs of post ids; rename one of each).
