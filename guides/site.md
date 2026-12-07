# Site

Set the site title, description, footer, default language and page size, and know where posts are.

Owner token needed; conventions are in `blog guide write`.

```sh
blog guide write
```

## Settings

`PUT /api/v1/settings/{key}` with `{"value": ...}`. All are optional: a fresh site renders
with the defaults. A malformed value falls back to its default.

| Key | Value | Default |
|---|---|---|
| `site_title` | string | "Untitled site" |
| `site_description` | string | empty |
| `site_footer` | string | empty |
| `site_lang` | language code (`en`, `pt-br`) | `en` |
| `site_languages` | array of language codes | `[site_lang]` |
| `multilang` | `"by_lang"`: each language of `site_languages` has its own lists; `"off"`: the whole site is in `site_lang`: each group is listed once at `/<slug>` (its `site_lang` post, else its original, whatever its language) and `/<lang>/...` redirects (301) to the same path without the prefix; the list is kept for later | `"off"` (sites from before it: `"by_lang"` when they used two languages) |
| `site_menu` | array of up to 8 distinct items in menu order: `{"tag": <id>}` (its tag page in the page's language; left out while it has none), `{"page": <post id>}` (a published page or post, in the page's language when it has that translation; left out once unpublished or deleted), `{"label": "GitHub", "url": "https://github.com/me"}` (label 1-40 characters; `https://`, `http://`, `mailto:` or a path on this blog such as `/about`; links to other sites get `rel="noopener"`). `[]` clears it; anything else, `javascript:` and `data:` addresses included, is refused with `input.invalid`. The reader's main menu. Replaces the deprecated `site_menu_tags` (up to 6 tag ids), which is read only while `site_menu` was never set: write `site_menu` | none |
| `site_per_page` | integer 1-50 | 10 |
| `site_timezone` | IANA zone name (`Asia/Ho_Chi_Minh`; an alias is stored canonical; `GET /api/v1/timezones` lists them): the day readers see and where archive years start, and the admin's scheduling clock. Feeds, sitemap, JSON-LD and API times stay UTC; no page names the zone | none: UTC |
| `site_icon` | `/media/...` path of an uploaded image, or an https URL (no spaces, quotes, `..` or `%` in a site path, at most 2048 bytes; `PUT` refuses anything else with `input.invalid`; also a field in Settings > General): the site icon and installed-app icon | the plumblog logo |
| `site_image` | same forms and rule (also a field in Settings > General): the social card of pages without a cover (needs `origin`) | none |
| `site_comments` | `true` or `false` | `true` |
| `anonymity` | `true` or `false`: no sign-in log, passkey names, revoked tokens or time zone are kept, public dates show the day only, uploads lose all metadata and get random names, the system log keeps 7 days; `site_timezone` is refused while on (409 `settings.anonymity_on`); a signed-in owner only, never a token (403); switching off brings nothing back. Older images: `blog guide media-clean`; `blog deploy` also turns off Workers Logs and Logpush | `false` |
| `cloudflare_plan` | `"free"` or `"paid"`: the plan the limits are tuned for; `blog setup` and `blog deploy` detect the account's plan, and `"paid"` is refused while it reads as free; a signed-in owner only | `"free"` |
| `upload_daily_bytes` | integer 0 to 2^40: bytes of uploads a UTC day; a signed-in owner only, never a token (403) | 2147483648 (2 GiB) |
| `media_file_max_bytes` | integer 20 MiB to 5 GiB: the largest file one upload takes; files over 20 MiB go in parts (`blog guide media-files`); owner (a token with `settings.manage` too) | 524288000 (500 MiB) |
| `write_daily_rows` | integer 0 to 1000000: database rows one user's API tokens and non-owner sessions together may write a UTC day (each write reserves 40 first); a signed-in owner only, never a token (403) | 25000 |

Without a `site_icon`, tabs and home screens show the plumblog logo. With one, its PNG home screen icons (iOS `apple-touch-icon`, 192 and 512 for install prompts) are drawn by the admin: they appear after the owner opens Settings in the admin once, and again after a theme color change. Backups do not carry them, so open Settings after a restore too.

Both caps work on Cloudflare's Free plan. `write_daily_rows` keeps one user, whatever its number of tokens, to about a quarter of the Free plan's 100 000 rows written a day; the owner's own signed-in session has no daily cap (300 a minute still applies), and four or more users together still can use it all. Lower them if a token might leak; raise `write_daily_rows` for a big import (`blog guide import`). Anonymous searches are not limited per minute on the Free plan (issue #197).
Adding or removing a site language (or switching `multilang`) rebuilds its post lists in the same save (about 3 rows per group plus 2 per tag; 9,203 at 2,000 posts in pairs). Turning `multilang` off, or changing `site_lang` while it is off, is refused, 409 `settings.multilang_slug_clash`, while two live posts or pages of different groups share a slug, in any language, or a live post has a reserved slug (`clashes`: pairs of post ids; rename one of each).
If that would pass what is left today, the save is refused before writing: 429 `settings.languages_over_d1` (Free plan's 100 000)
or `settings.languages_over_budget` (a token's budget). Retry after `resets_at`. One save that adds or removes languages may also read at most 1,000,000 rows (adding a language works up to about 18,000 posts in pairs); one that switches `multilang` on or off may use at most 40% of the Free plan's day, 2,000,000 reads and 40,000 writes. A bigger rebuild is refused, 429 `settings.languages_over_save` (`estimated_reads`, `limit_reads`, `estimated_rows`, `limit_rows`), and waiting does not help: add the languages back one at a time. Turning `multilang` back on rebuilds only what changed while it was off.
The owner sets `upload_daily_bytes` in the admin (Settings > General, "Daily upload limit", in GB, counted in 1024s like every size the admin shows) and `media_file_max_bytes` next to it ("Largest file", in MB); `GET /api/v1/media/usage` shows today's use and the largest file (`file_max_bytes`).

`site_comments: false` hides the comment form on every post and refuses new comments (approved ones stay visible; moderation still works). Changing a setting changes the public site at once. Set `site_lang` before publishing:
changing it moves that language's posts to `/<slug>` and breaks old links.
The first `blog setup` sets `site_lang` from the CLI language (`--lang`, `PLUMBLOG_LANG`, OS locale, else `en`); later runs never touch it.

## Where a post is

- Default language (`site_lang`): `/<slug>`. Any other language: `/<lang>/<slug>`, never at `/<slug>`.
- Not usable as a slug in the default language: `page`, `tag`, `series`, `archive`, `search`,
  `theme`, `plugin`, `media`, `admin`, `api`, `healthz` (400 on `slug`); another language may.
- `status: published` with a future `published_at` is 400 `post.published_in_future`: use
  `scheduled`. The home page lists the default language only.
- Only published posts and pages are public (drafts, scheduled, trashed: 404). Unpublish: `PATCH` `status: "draft"`, `published_at: null`.
- Index pages: `/tag` and `/series` (`/<lang>/tag`, `/<lang>/series`) list every tag or series
  of a language with its post count, `/archive` lists the years; an index with nothing in it is a 404.
  A post page shows up to 3 related posts (same language, shared tags).
- Listings are numbered (`/page/2`); a page past the last, or past 10,000 posts, is a 404.
- Feeds: `/feed.xml`, `/rss.xml`, `/feed.json` (default language), `/<lang>/feed.xml` for others.
