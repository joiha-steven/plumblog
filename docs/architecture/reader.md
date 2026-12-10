# Reader site: routing, redirects, URLs, slugs

## Reader site

Home, pagination, tag/author/series pages, yearly archive, search (accent-insensitive; Vietnamese `d-stroke (U+0111)` normalised to `d`), related posts by tag, RSS/Atom/JSON Feed per language, sitemap, `robots.txt`, `llms.txt`, full SEO (meta, JSON-LD, hreflang, canonical), friendly 404 with suggestions, light/dark toggle.

Navigation feels instant without JS frameworks: Speculation Rules prefetch, cross-document View Transitions.

Security headers on every answer, set by the JS entry (`crates/worker/js/entry.mjs`, `secure`) so
Cache API and R2 hits carry them like wasm answers, 304s and 404s included: `X-Content-Type-Options:
nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: strict-origin-when-cross-origin`,
`Content-Security-Policy: frame-ancestors 'none'; object-src 'none'; base-uri 'self'`, and over
https
`Strict-Transport-Security: max-age=31536000` (no `includeSubDomains`, which would bind the owner's
other hosts; no preload). Each only where the answer has none, so the admin keeps its own CSP and
`same-origin` referrer policy; an answer whose CSP sets `frame-ancestors` gets no `X-Frame-Options`,
which would override it (the editor frames its draft preview, `frame-ancestors 'self'`). Reader
pages also carry a `script-src` made from their own markup (decision `2026-12-10-reader-
script-policy`, `crates/worker/src/pages/script_policy.rs`): `'self'`, `'inline-speculation-rules'`
and the hash of every inline script when the page has speculation rules, the hash of each inline
script, the origin of each external one, and the hosts enabled plugins declare (the renderer ends a
page with a comment naming them, which the Worker reads and removes). It travels as `x-plumblog-
script-src` through the Cache API and the R2 copy's metadata, and entry.mjs joins it to the CSP and
never sends the header. A page with an inline event handler or a `javascript:` URL, or a policy over
1200 bytes, gets none and a `reader.script_policy_skipped` log line. No style CSP. A theme cannot
change these headers: templates only make the body (a `<meta http-equiv>` in it can only add a
policy in the browser, never loosen the header), and no theme or plugin file sets response headers
(`tools/worker-test/theme.test.mjs`, "a pushed theme cannot loosen"). Static assets (`/theme/...`,
admin files) are served by Cloudflare
before the Worker and get only the `_headers` rules: a `/*` rule (admin-build) gives every one
`X-Content-Type-Options: nosniff` and `Strict-Transport-Security: max-age=31536000` and sets no
`Cache-Control`, so the per-path cache rules keep theirs. A plain `http://` request to the Worker
answers 301 to the same `https://` URL on the default port (308 for other methods, which keeps the
method)
before anything else, so a first visit reaches HSTS (decision
`2026-12-03-http-to-https-at-the-entry`); `localhost`, `127.0.0.1`, `[::1]` and `*.localhost` stay
on http for `wrangler dev`. Cloudflare answers Cache API matches with the zone's Browser Cache TTL
in `Cache-Control` (seen on the demo: `max-age=14400` on hits, `max-age=0` on misses, so returning
readers kept a stale page for 4 h), so
every stored copy also keeps the intended value in `x-plumblog-cache-control` (`pages::cache::INTENDED`, entry.mjs `INTENDED`), which a hit puts back and never sends.

Redirects: a path with no page (a missing feed included) is looked up in `redirects` before the 404
(one primary-key read, only then; pages that exist read nothing extra) and answers 301 to the stored
target. A slug change stores `/<lang>/<slug>` for the old and new URL in every language, the default
one too, so a row never depends on `site_lang`; owner rows are paths as given. On write `from` is
encoded as requests arrive (non-ASCII percent-encoded, uppercase hex) and loses a trailing slash;
`to` is only encoded (`/vi/` and `/search?q=a/` stay); `from` with a `?query` or `#fragment` is
refused (400 `redirect.from_invalid`). The reader matches a root URL `/x` (or `/author/x`) as itself
or as `/<default lang>/x` (`/<default lang>/author/x`); a request for the default language's
prefixed URL
answers a stored row directly (one hop), else redirects to the root and answers `/<default lang>/x`
targets as `/x`. Chains and loops are collapsed on write across both spellings, and a post that
becomes live (save, restore, scheduled publish) deletes the rows away from its path in either
spelling. Writing a row also rewrites every row that pointed at its `from` (either spelling), so new
chains do
not form. Rows written before that, or a post rename that lands on an owner row, can still chain:
the lookup is one recursive statement that follows up to 5 hops (each URL as `/x` or `/<default
lang>/x`), answers the last target, and on a cycle or a sixth hop logs `redirect.loop` and answers
404. A row pointing at a non-site path (`//host`, a scheme, whitespace) or at its own URL is refused
the
same way. One language check (`plumblog_model::is_lang`) serves the reader, the store and, as GLOB,
the SQL. A stored row's 301 carries `Cache-Control: public, max-age=3600` (a post may take the old
address back, so browsers must not keep it forever) and is never kept by the edge, like 404s
(`no-store`). A shape redirect (a trailing slash, `/tag/<any>/page/1`, the default language's
`/<lang>/...`
to the root, `/page/1`...) is the same until the content version moves, and is kept at the edge
under the versioned page key like a page (the JS entry answers a repeat without wasm) only when its
target renders a page (#269): the cache is bounded by real content, one entry per real URL shape,
and a random URL (a 404 target) is answered, never kept. It is not free to decide: the redirect is
returned after the content version, settings and theme reads, and on a miss the target is rendered
once more to check it, a render that is thrown away; a hit costs none. The favicon's 302 uses the
same cache path. A request with a query string neither reads nor fills that cache (the key has no
query) and its redirect keeps the query: `/en/x?utm=1` answers 301 to `/x?utm=1`. When both `/x` and
`/<default>/x` have rows the exact spelling answers, on every store. The owner's `PUT /redirects`
refuses a `from` that is a published post's path in either spelling (400 `redirect.from_live`): the
row would hide the post. It also refuses a loop (400 `redirect.loop` on `to`): when following the
stored rows from `to`, as the reader does with the default language, ends at `from` in either
spelling
or is refused (a cycle, a sixth hop). Before, the store silently deleted the other row; it still
collapses loops for slug changes, which must not fail. A tag or series address change and a merge
store rows like an author's: `/<lang>/tag/<old>` -> `/<lang>/tag/<new>` (`/series/` alike), one per
language the tag (series) has published posts in, in the same batch as the change, guarded on the
slug
read and retried up to 3 times on a lost race; `/tag/x` and `/series/x` are the default language's
spelling of `/<default lang>/tag/x`, like `/author/x`. Rows pointing at a trashed post stay (a
restore brings it back) and go when the post is deleted for good. A profile write that renames an
author is guarded on the slug it read (`WHERE slug = old`) and re-reads, up to three times, when
another
rename got in between.
Folder redirects (#450, decision `2026-12-07-folder-redirects`): an owner `from` ending in `/*`
(`/category/*`) is a rule in its own table, `redirect_prefixes` (a release before 0034, v0.1.1, or
the previous Worker in an update window, stores such a `from` as one plain `redirects` row matching
only its literal path; a DELETE of the rule and an edit that `replaces` it remove that plain row
too, #690) (folder `/category/` as primary key; at most 50, `store::MAX_FOLDER_RULES`, counted in
the write: 409 `redirect.limit_reached`). `to` ending in `/*` keeps the rest of the path
(`/category/news` -> `/tag/news`); any other path takes the whole folder there. It answers only
after the exact lookup missed, so a page and an exact row always come first: one more primary-key
read, `from_prefix
IN` the request's folders (deepest first, at most 8 from the top; none for a root path like `/old-post`), the deepest rule winning, then the same 301 as a stored row. Writes refuse a rule whose every visitor would land in another rule's folder (400 `redirect.loop` on `to`), and bump the content version; `blog restore` refuses a backup with such a pair before writing anything
(`cli.error.restore_redirect_chain`), so the reader takes one rule per request and never checks the
target again: a second lookup cost about 1.3 KB of worker wasm and a D1 read. Old image URLs cannot
map by folder (media paths carry ids): an import writes one exact row each. A write also walks both
kinds together (#502, `refuse_loop` in `api/v1/redirects.rs`): from the new target through exact
chains, then the folder rule of a path no row matches, up to `MAX_HOPS` turns, one lookup each, and refuses when it comes back to the new `from` (or into the new rule's folder); `blog restore` does not repeat this walk.

URLs: `/` and `/page/N` (home, the default language only, like `llms.txt` and the 404 page's suggestions), `/<lang>/` and `/<lang>/page/N` (the home of another site language, issue #87), `/<slug>` (post in the default language), `/<lang>/<slug>` (post in another language), `/tag/<slug>`, `/series/<slug>` and `/author/<slug>` (each with `/page/N`; the default language's posts),
`/<lang>/tag/<slug>`, `/<lang>/series/<slug>` and `/<lang>/author/<slug>` (another site language's,
issue #132), `/archive/<year>`, `/<lang>/archive/<year>` (by_lang: one archive per site language, of
its own posts; `/archive` is the default language's; a language with no post has none: 404), the
index pages `/tag`, `/series`, `/archive`, `/<lang>/tag`, `/<lang>/series` and `/<lang>/archive` (a
footer link per page language, hreflang between them, sitemap entries like the tag indexes),
`/search?q=` (search in the default language) and `/<lang>/search?q=` (another site language's,
issue #131). One URL per page: trailing slashes and `/page/1` redirect (301), and
`/<default-lang>/<slug>` redirects to `/<slug>`; a post of another language at `/<slug>` is a 404,
never a guess. While
`multilang` is off (the default) the site is in one language and this changes (decision
`2026-12-01-multilang-switch`, "Off: reader"): `/<slug>` serves the group's representative, which is
the post in the site language with that slug, else a post written in another language that stands
for its group (no published version of its kind in the site language, and the smallest id; a page
follows the
same rule among pages), in the site language's chrome with the article keeping its own `lang`, and
with no notice, `noindex`, badge or switcher (`Site.mark_languages` false); a translation is read at
`/<lang>/<slug>` (decision `2026-12-05-off-translations`, which reverses the old "a translation's
slug is a 404"): canonical to itself, indexable, the site's chrome with the article in its own
`lang`,
hreflang among the group's versions (the representative at its root URL), listed in the sitemap, no
comment form (comments stay on the representative's page); One rule for `/<lang>/<slug>`: it serves
the version of that language and slug when the group has one (the representative itself, which is
read at `/<slug>`, is a 301 to it), and is a 404 otherwise (a slug the language has no version of is
never answered with another language's post). Every other `/<lang>/...` path (home, `/page/N`, tag,
series, author, `/tag`, `/series`, `/search?q=`, feeds) is a 301 to the same path without the
prefix, computed from the path and never stored in `redirects`. Every link to a representative is
`/<slug>` (lists, related posts, prev/next, feeds, sitemap, JSON-LD, canonical); feeds and
`llms.txt` list
each group once (the main language's listing, so originals in other languages are included), where
by_lang stays strict per language; the sitemap lists each group's own post at `/<slug>` and every
other version at `/<lang>/<slug>`, hreflang among them, except a translation whose slug the router
answers under a prefix (`archive`, `tag`, `series`, `search`: `routes::is_lang_owned`, left out of
the
sitemap and the hreflang), and, when the list was cut (one row past the 50,000 limit is read to tell), a group with no version in the main language (its own post may be among the rows not read). The archive follows the same rule: `/archive` counts, and `/archive/<year>` lists, each group once by its representative at `/<slug>`, so a year holding only translations is no year
(`ReaderFilter::YearReps`, `reader_years_reps`, `reader_year_counts_reps`; one statement each, an
ordered range of `posts_by_date` with a group probe for rows in another language); by_lang keeps
every row. A tag, series or author page exists when the site language's listing has an entry for it,
whatever the entry's language (so one used only by an original written elsewhere has a page, an
index
line, a count, a sitemap line and a footer link; the post links the plain `/tag/<slug>`). `/<word>/`
is a post with a trailing slash (the site language's, or a representative) else, for a language in
the stored `site_languages`, the path without the prefix; any other word is a 404 (a stored redirect
may answer), never a redirect home. A post renamed in another language left `/<lang>/<old>`:
`/<old>` also looks under each stored language and a target `/<lang>/<slug>` is answered as its
representative's root URL, one hop. Prev/next and related posts are among the representatives
whatever their language (`reader_neighbours_reps`, `reader_related_reps`), so an original in another
language has both and is a neighbour of the main posts around it. A page number past the last page
is a 404
decided from the listing's count, and one whose offset reaches 10,000 is a 404 before any query.
Language switcher and not-translated page: with two or more site languages every reader page shows
the languages in the header (`page.languages`, built in `render` from `site.languages` and the
page's alternates; plain links, no JS), each by its own name (theme key `lang.<code>`, the code when
the
theme has none), the current one marked `aria-current` and not a link, the others with `hreflang`
and `lang`. A link goes to the page's version in that language when it has one (a post's
translation, the other home, the same tag or series), else for a post to `/<lang>/<slug>` of its
original, else to that language's home. `/<lang>/<slug>`, for a site language other than the default
with no post of
that slug, serves the default language's post with that slug (404 when there is none, for the
default language, and for a language the site does not list): status 200, the page's chrome and UI
text in `<lang>`, the article keeping the original's `lang`, a notice above the title, `<link
rel="canonical">` to the original, `<meta name="robots" content="noindex">`, no hreflang, and no
sitemap entry;
comments stay the original's and post to its URL. It is cached like any page (path key, content
version), so publishing the translation replaces it. Translations link both ways (hreflang,
`x-default` = the default language's version, in the page and the sitemap); a comment form posts to
`<post url>/comments` (while `multilang` is off that is `/<slug>/comments` for any representative,
found by
`reader_post_rep`; a translation, or a `/<lang>/<slug>/comments`, is a 404 there). `page`, `tag`,
`series`, `author`, `archive`, `search`, `theme`, `admin` and `api` are not valid new slugs, but a
post already stored with one stays reachable (see the log, #131 and #132). Tag and series pages are
per language like the homes: a tag or series has no language; its page, like a home and an author
page,
lists each translation group once, by its post in the page's language, else by its original
(smallest published id) at the original's own URL (a series in reading order: `series_position`,
then date, then id), `/<default-lang>/tag/<slug>` and `/series/...` redirect (301) to the root form,
an unlisted language is a 404, and a tag or series with no published post in a language is a 404
there and not
in the sitemap (never an empty page). Page 1 carries hreflang to the same tag or series in the other
languages that have posts for it (`x-default` = the default language's when it has some), and the
sitemap lists each such page per language with the same set. A post page's series line and tag links
point at the post's language. Index pages: `/tag` and `/series` list every tag or series with a
published post in the page's language, alphabetical (case-insensitive, Vietnamese accents folded, so
an accented vowel sorts as its base letter and d-stroke as d), each with the number of entries its
page lists (fallbacks included) and a link to that language's page; a series shows its description.
They use the reserved prefixes, so no new reserved slug. `/<default-lang>/tag` redirects (301) to
`/tag`, an unlisted language is a 404, and an index with nothing in it is a 404, never an empty
page; a post stored with the slug (`/series`, `/vi/tag`) is served first, as for `search`. They are
one page (no paging), carry hreflang to the other languages that have the same index, and are in the
sitemap only when non-empty. `/archive` lists every year with published posts, newest first, with
counts, linking to `/archive/<year>`; archives are not per language (`Filter::Year` lists every
language), so there is no `/<lang>/archive` and no hreflang. The footer links Tags, Series and
Archive to the page language's index pages, each only when that index is non-empty for that language
(a fresh site shows none; the archive link is shared by every language); no extra query: the
settings read
every page makes is one statement that also returns five `EXISTS` flags for the page's language
(`reader_settings`; the language comes from the path, else `site_lang`), so a failed read fails the
page as before. A post stored at `/<lang>/tag` or `/series` (served before the index) hides that
index's footer link, hreflang and sitemap entry. An unlisted language's post pages show no index
links. The
cron prerender does not store the index pages (its budget is full: `prerender.rs`); they render on
the first request. Related posts: a post page lists up to 3 published posts of the same language
sharing a tag, most shared tags first, then newest, never the post or its translations
(`post.related`: title, url, date; one query, `reader_related`, run only for a post with tags); a
static page lists
none; the spring theme shows them after the article and before the comments, hidden when empty.
Author pages follow the same rules, keyed by the user's `slug`: heading = `display_name`, never
login, role, email or disabled state; a disabled author's published posts stay listed; an author
with no published post (kind `post`) in a language is a 404 there. A post page's byline ("By
<name>", linking
the author page in the post's language) comes from the post's own query (`users` joined by primary
key: one more row read, no extra query), is also JSON-LD `author` (`Person` with name and url; the
site author stays the fallback), and is left out of static pages; in a language the site does not
list it is the name without a link. Search is per language, like the homes: it finds posts and pages
and
lists each translation group once, the page's language's version when it has one, else the group's
original (one FTS query, about 26% more rows than a one-language search: every language's hits plus
one group probe each); `/<default-lang>/search` redirects (301) to `/search` keeping `q`, and
`/<lang>/search` for a language not in `site_languages` is a 404. The page's `lang`/`dir`, UI text
and
search form (`site.search_url`) follow the page language, so every Vietnamese page submits to
`/vi/search`. Search reads the store (one query; FTS syntax in the query is quoted away by
`store::search`), keeps the first 100 characters of the query and shows the 20 newest matches,
saying so when there are more; result pages are `noindex`, `no-store` and skip the page cache, since
neither the query
nor store changes are in its key. A query without words shows the form and makes no query. Site
settings (`settings` rows, JSON values, written with `PUT /api/v1/settings/{key}`; the key rule `a-z
0-9 _ -` has no dot, so they are `site_*`): `site_title` (default: the core locale's
`site.title_fallback`), `site_description` and `site_footer` (empty), `site_lang` (the default
language, `en`),
`site_languages` (array, default `[site_lang]`; read by the language homes: `/<lang>/` exists for a
listed language only, and the homes' hreflang set is built from it; counted only while `multilang`
is `"by_lang"`), `multilang` (`"off"` or `"by_lang"`, default off: the site's languages are
`[site_lang]`), `site_per_page` (1-50, default 10), `site_icon` and `site_image` (a `/media/...`
path or an
absolute https URL, no spaces, quotes or `%` escapes in a path, default none; one rule,
`plumblog_model::site_image::site_image_ok`: `PUT` refuses anything else with 400 `input.invalid` on
`value` and stores nothing, so API, MCP and admin agree, and the reader still logs and ignores a bad
value stored before that or written to the database by hand), and `origin` as before. All eight are
read with
one query, a missing or malformed value falls back to its default (the bad ones are logged), so a
fresh site renders and no stored value can break a page; every settings write bumps the content
version. The store has no site clock, and no page shows a date the site never had: a feed is dated
by its newest post, else by the newest settings write (`settings.updated_at`, one query), else it
states no
date (Atom `<updated>`, RSS `lastBuildDate` left out); the sitemap's home entry has the newest
post's `updated_at`, or no `lastmod`. **Site time zone** (`site_timezone`, an IANA name; decision
2026-12-05-site-time-zone): no row is UTC. It decides only which calendar day an instant falls on:
the date a reader sees on a post, a related post and a comment (`Site.zone`, never serialised to
templates),
the year pages of the archive (`/archive/<year>` starts at local January 1, `year_bounds_in`) and
the archive's year list and counts (one offset, the zone's at New Year, in the SQL:
`Zone::year_offset`). Every instant stays UTC: stored times, feeds, the sitemap, JSON-LD, the API,
webhooks. A reader page shows the local day only, never the zone name, an offset or a time; but the
JSON-LD carries the
UTC instant beside it, so across many posts the offset narrows to about an hour: only anonymity mode
(UTC for readers, no zone stored) closes that. `PUT /api/v1/settings/site_timezone` takes a name or
an alias and stores the canonical one (`GET /api/v1/timezones` is the one list, and
`?resolve=<name>` also answers that name's canonical form; the admin never sends its browser's zone:
an old name a
browser reports (ICU's `Asia/Saigon`) is named from `web/admin/src/api/zone-aliases.gen.ts`,
generated from the table's aliases shaped like a zone (`Zone::browser_aliases`), so the note, its
button and the option say one name before the first paint: what the table in
`crates/model/src/zone/table.rs` offers; any other name is 400 `input.invalid` on `value`); the
system log records the key, never
the value. No zone database ships in the wasm: the table holds each zone's current rule as a POSIX
TZ string (with its code +11 KB gzip in the wasm, generated from jiff-tzdb by `scripts/zone-table`;
a test fails when it is stale and checks every zone against jiff for four years from the day after
its last explicit change (2026 at the earliest), except Africa/Casablanca, Africa/El_Aaiun,
Asia/Gaza
and Asia/Hebron, whose Ramadan shifts a rule cannot say), so a date before a zone's last rule change
may be an hour off near midnight. A time in the hour clocks skip is moved forward by the gap, a time
that happens twice is the earlier one (the same rule in `crates/model/src/zone` and
`web/admin/src/zone-clock.ts`). The admin reads and types times in the site's zone when it has one,
else in the
browser's own (Intl, never sent or stored): the schedule picker and the publish confirmation name the zone and its offset. Anonymity mode deletes the row and refuses it (409 `settings.anonymity_on`) while on; the reader ignores a surviving row; the whole site is then UTC (below, Anonymity mode).

Posts and pages are read from D1 (`pages/reader_db.rs`); the sample site (`crates/worker/sample/`)
is built only into tests and `/__seed`, never the Worker. The store keeps one excerpt per post
(written or automatic), so the theme always cuts it to `excerpt_words`. Pages carry an `ETag` of
content version plus engine version, so a returning reader gets a 304; 404 pages are never cached.
Feeds:
`/feed.xml` (Atom), `/rss.xml`, `/feed.json` (JSON Feed 1.1), 20 newest posts with full content and
absolute links, default language at the root and others under `/<lang>/`; plus `/sitemap.xml`
(hreflang alternates with `x-default` for translations; at most 50,000 URLs, logged when cut until a
sitemap index exists), `/robots.txt`, `/llms.txt`, all through the versioned cache. Public URLs
(canonical, feed and entry ids, sitemap) use only the site's configured origin (`blog setup` writes
it), never the request's Host header, so `*.workers.dev` and a custom domain give the same ids; with
none set they use a fixed `http://localhost` and the Worker logs `settings.origin_missing`. Feeds
and JSON-LD are formats, so `render` builds them; the theme prints the meta tags (Open Graph,
Twitter
card, hreflang) from `page.seo`. A post or page with a cover gets `og:image` (+ `:width`, `:height`,
`:alt` when it has one), `twitter:image` and `twitter:card` `summary_large_image`, and JSON-LD
`image`, all one absolute URL on the configured origin: the cover is the widest stored WebP up to
1600 px, else the original when it is a JPEG, PNG, WebP or GIF of at most 5 MiB, else the widest
stored
WebP of any width, else the original, always with the chosen file's real size, read by joining `media` into the post's own query (no extra read; the cover figure's `<img>` and a preload use the same image, and its `<picture>` takes AVIF then WebP `sources` from the stored sizes); with no origin set there is no image tag at the site default image either.

Slugs: letters and digits of any script, single inner hyphens, NFKC and lowercase
(`plumblog_model::slug::is_valid`, 100 chars for posts, 64 for tags, series and authors); Latin
titles fold to ASCII in the admin. Stored decoded; every emitted URL and stored redirect
percent-encodes non-ASCII bytes with one encoder (`slug::encode_path`); the reader decodes strictly,
301s any other spelling
(lowercase hex, raw bytes) to the uppercase form without caching it, and also accepts the older ASCII rule, so no existing URL changes.
