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
| `site_menu` | array of up to 8 distinct items in menu order: `{"tag": <id>}` (its tag page in the page's language; left out while it has none), `{"page": <post id>}` (a published page or post, in the page's language when it has that translation; left out once unpublished or deleted), `{"index": "tags"}` (the tag, series or archive index while it has something to list, or `"feed"`, the page language's feed; labelled by the theme), `{"label": "GitHub", "url": "https://github.com/me"}` (label 1-40 characters; `https://`, `http://`, `mailto:` or a path on this blog such as `/about`; links to other sites get `rel="noopener"`). `[]` clears it; anything else, `javascript:` and `data:` addresses included, is refused with `input.invalid`. The reader's main menu. Replaces the deprecated `site_menu_tags` (up to 6 tag ids), which is read only while `site_menu` was never set: write `site_menu`. `site_footer_menu` takes the same items: the footer menu (Settings > Appearance > Options); with no row it lists `{"index": "tags"}`, `"series"`, `"archive"` and `"feed"`, and `[]` shows none | none |
| `site_per_page` | integer 1-50 | 10 |
| `site_timezone` | IANA zone name (`Asia/Ho_Chi_Minh`; an alias is stored canonical; `GET /api/v1/timezones` lists them): the day readers see and where archive years start, and the admin's scheduling clock. Feeds, sitemap, JSON-LD and API times stay UTC; no page names the zone | none: UTC |
| `site_icon` | `/media/...` path of an uploaded image, or an https URL (no spaces, quotes, `..` or `%` in a site path, at most 2048 bytes; `PUT` refuses anything else with `input.invalid`; also a field in Settings > General): the site icon and installed-app icon | the plumblog logo |
| `site_logo`, `site_logo_dark` | same rule; an upload must be SVG, PNG, WebP or JPEG (also in Settings > General): the header shows it in place of the title, `_dark` in dark mode. Not the icon, which stays square | none: the title |
| `site_image` | same forms and rule (also a field in Settings > General): the social card of pages without a cover (needs `origin`) | none |
| `site_comments` | `true` or `false` | `true` |
| `anonymity` | `true` or `false`: no sign-in log, passkey names, revoked tokens or time zone are kept, public dates show the day only, uploads lose all metadata and get random names, the system log keeps 7 days; `site_timezone` is refused while on (409 `settings.anonymity_on`); a signed-in owner only, never a token (403), and turning it on asks for the password or a passkey; switching off brings nothing back. Older images: `blog guide media-clean`; `blog deploy` also turns off Workers Logs and Logpush | `false` |
| `cloudflare_plan` | `"free"` or `"paid"`: the plan the limits are tuned for; `blog deploy` detects the account's plan, and `"paid"` is refused while it reads as free; a signed-in owner only | `"free"` |
| `upload_daily_bytes` | integer 0 to 2^40: bytes of uploads a UTC day; a signed-in owner only, never a token (403) | 2147483648 (2 GiB) |
| `media_file_max_bytes` | integer 20 MiB to 5 GiB: the largest file one upload takes; files over 20 MiB go in parts (`blog guide media-files`); owner (a token with `settings.manage` too) | 524288000 (500 MiB) |
| `write_daily_rows` | integer 0 to 1000000: database rows one user's API tokens and non-owner sessions together may write a UTC day (each write reserves 40 first); a signed-in owner only, never a token (403) | 25000 |

Without a `site_icon`, tabs and home screens show the plumblog logo. With one, its PNG home screen icons (iOS `apple-touch-icon`, 192 and 512 for install prompts)
are drawn by the admin: they appear after the owner opens Settings in the admin once, and again after a theme color change. Backups do not carry them, so open Settings after a restore too.

`site_comments: false` hides the comment form on every post and refuses new comments (approved ones
stay visible; moderation still works). Changing a setting changes the public site at once. Set
`site_lang` before publishing: changing it moves that language's posts to `/<slug>` and breaks old
links. The first `blog setup` sets `site_lang` from the CLI language (`--lang`, `PLUMBLOG_LANG`, OS
locale, else `en`); later runs never touch it. Daily caps and language-change costs: `blog guide limits`.
Search Console and other ownership checks (DNS TXT record or `<meta>` tag): `blog guide domain`.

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
