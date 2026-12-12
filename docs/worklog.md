# Work log

What got done, day by day, newest first. Short: the why behind a choice belongs in a decision
file in `docs/decisions/`, the detail in the PR or issue. The PM writes it once a day; feature PRs never touch it.

## 2026-12-12

Done:
- **v0.1.2 Alpha released.** Signed and attested; a v0.1.1 `blog update --check` sees it;
  notes are the CHANGELOG section after a truth pass (#835). The first tag run failed its
  file-set check on a stray CI artifact and was re-tagged before publish; the release job now
  downloads only release artifacts and the dry run checks the same file set (#837). Windows
  CLI tests needed LF checkouts: one repo-wide `.gitattributes` rule (#835).
- **Deploy to Cloudflare button.** The release run could not build the `deploy` branch
  (`worker/.gitignore` in the bundle); packers drop it and refuse `.git*` (#839), and a
  by-hand `deploy_tag` run built the branch for v0.1.2 (#842). Not yet clicked for real.
- **Update check.** GitHub's API limits Cloudflare's shared addresses (403), so the admin's
  check fell back to nothing; it now reads the tag from the release page (#841, decision
  `2026-12-12-update-check-release-page`; ships in 0.1.3). The update counter is deployed
  (decision `2026-12-08-update-site-count`).
- **Last 0.1.2 issues.** Comments: Email binding kept on deploy (#829), comment pages past 100
  (#831), compact comment type (#832), `blog theme check` knows the comments fields (#833);
  #621 closed. Packages: `blog theme/plugin update` (#830), failed install changes nothing
  (#828), own-account update docs (#827); #456 closed.
- **Tests.** Media backfill flake was the test's wait, fixed with a forced race (#836); upgrade
  matrix and window tests run v0.1.2 (#838).
- **Docs and site.** README for 0.1.2 with a "Not there yet" list and two new pictures (#843);
  landing updated with real-screen scenes, Lighthouse 100 on / and /features.
- **Demo.** Deployed main `5694ca53`; Settings > Update says up to date at 0.1.2.

Open:
- #457 the Deploy button needs a real click by the owner.
- #651 needs a Free-plan Cloudflare account.
- #723, #622 after 0.1.2 by decision.

## 2026-12-11

Done:
- **Backups.** Weekly backup plugin: D1 dump to R2, verified, kept 4 weeks (#702); encrypted
  backups with a key the owner keeps (#795, decision `2026-12-11-encrypted-backups`);
  `blog backup check` proves the newest copy restores (#806).
- **Updates that protect the site.** A theme update that cannot show your pages goes back by
  itself (#802); Use and Roll back are tried the same way, and say plainly when a broken theme
  stays live (#813, #816, decision `2026-12-11-use-auto-revert`). Per-package automatic patch
  updates (#798, decision `2026-12-11-package-auto-update`). Admin can update installed
  themes and plugins; new hosts are asked again (#775, #782, #786).
- **Comments.** Owner email digest (#755), `comment.approved` / `comment.replied` webhooks
  (#785), notices for waiting comments (#693), initial-letter avatars (#774)
  (decision `2026-12-11-comment-events`).
- **Spring and editor.** Magazine folio, author lines and system-fonts switch (#773, #776,
  #759); the editor takes the picked style's type, with a parity test (#737, #777, #793, #801;
  decision `2026-12-11-editor-type-first-wave`).
- **Speed and CI.** Admin app.js back under the mobile LCP cliff with its own cap (#780,
  decision `2026-12-11-app-js-cap`); editor and Comments paint sooner (#781, #784, #803). Nine
  CI shards (#792); a Worker test file missing from `shards.json` still runs (#796, decision
  `2026-12-11-unlisted-tests-run`); fuzz nightly green again (#814).
- **Docs.** README and release-notes draft for 0.1.2 (#788, #807); analytics guide says what
  the blocked Cloudflare beacon does (#794, #809); deploy and restore name the posts-rerender
  step (#800, decision `2026-12-11-rerender-hint`).
- **Demo.** Deployed main `78f8a408` (with #798, #702, #795). Reader Lighthouse on 6 pages:
  desktop 100 / 100 / 93 / 100, mobile 98-99 / 100 / 93 / 100, CLS 0. Best Practices 93 comes
  only from the zone's Cloudflare Web Analytics beacon. A 15-minute tail was clean.
- **Drills (Cloudflare, throwaway sites).** Both backup drills passed: restore from a plain
  backup, and from an encrypted one. The second also ran `blog backup check` on a real
  encrypted copy (no key and a wrong key refuse; the right key: 23 tables, 132 rows clean, no
  scratch DB left) and restored that copy into a second new site with identical content hashes.

Open:
- #805 code-length list waits for the open PRs that touch long files.
- 0.1.2 is tagged by the owner (done 2026-12-12).

## 2026-12-10

Done:
- **Comments.** Trust or block a browser (#647), threads and the owner's reply in the queue
  (#645), the comments script: reply, preview, edit, delete, forget (#641)
  (decisions `2026-12-10-comments-trust-block`, `2026-12-10-comments-threads-and-author-reply`,
  `2026-12-10-comments-notices`, `2026-12-10-comments-mail-digest`).
- **Sections.** Flag tags as sections; the first is the primary one (#671, decision
  `2026-12-10-sections`).
- **Spring.** Book and Magazine styles (#691, #701; decisions `2026-12-10-spring-book-style`,
  `2026-12-10-spring-magazine`); right-to-left pages (#740, #761, #752); a style can carry its
  own type (#669, decision `2026-12-10-type-per-style`).
- **Quality gates.** Accessibility gate with axe in CI (#666); 44 px touch targets with a
  gate (#728); dependency audit (#661); fuzz targets (#668); threat model (#675); upgrade
  golden test v0.1.1 to this tree (#664); migrations only add (#687); restore golden test
  (#681); interrupted deploy and update tests (#724, #683); scheduling edges and failed cron
  jobs reach the System log (#665, #703, #712).
- **Security.** Reader CSP cannot be loosened by a pushed theme (#667); script policy built
  from the page's own markup (#738); pushed theme files sandboxed (#743); more IPv6 ranges
  refused by the SSRF guard (#736); token reads limited, new tokens expire (#735);
  a known browser gets its own sign-in budget (#710).
- **Code health.** ARCHITECTURE.md split into `docs/architecture/` (#708); long files split
  (#615: #734, #742, #744, #747, #748, #750, #751, #757, #762).
- **Decisions.** Merge queue: status quo with a main-red playbook (#766, decision
  `2026-12-09-merge-queue`); core audit (#725, #764, decision `2026-12-10-core-audit`).
- **Perf.** Baseline at 1.7k/8.5k/15k posts; the admin list no longer scans every post (#739).

## 2026-12-09

Done:
- **Typography engine.** Core engine and font sets (#612), Spring on it (#627), exact editor
  preview (#624), reading-layout sheet and specimen post in six languages (#623)
  (decisions `2026-12-09-typography-engine`, `2026-12-09-exact-preview`,
  `2026-12-09-reading-layout`).
- **Comments.** One module (#626), trusted browsers and replies (#637, migration 0041), threaded
  reader page (#640), comments script (#641) (decision `2026-12-09-comments-module`,
  `2026-12-09-comments-trusted-browsers`).
- **Packages.** Plugin packages: format, install, activate (#555, #564, #580); remove a
  version (#586); stopping a plugin keeps its roll-back target (#582); daily update check for
  installed themes (#562); problems typed and said from the locale (#600).
- **Cache.** Cache rules in the pure `plumblog-cache` crate (#570), weak ETags, edge-cached
  media, immutable theme assets (#572) (decision `2026-12-09-cache-engine`).
- **Settings and admin.** One layout standard across Settings (#613, #629, #638), sticky Save
  (#573), many mobile Lighthouse 99 to 100 fixes (#579, #581, #588, #593).
- **Spring.** Footer in one row with an editable menu (#605), language chips and a date style
  (#607).
- **Other.** Scheduled posts publish on time (content version moved by triggers, #578);
  language-change guard by post count (#631); media clean moved to the CLI (#633); merge-queue
  prep (#620).

## 2026-12-08

Done:
- **Packages.** Themes install from one signed zip (#538, #540), live in R2 and switch without
  a deploy (#488), with Appearance to install, switch and roll back (#546)
  (decisions `2026-12-08-package-zip`, `2026-12-08-package-key-pin`,
  `2026-12-08-package-updates`).
- **Deploy button and updates.** First-run setup for Deploy-button installs (#539, #541,
  decision `2026-12-08-first-run-setup`); admin core update with canary and roll back (#499);
  `blog setup owner` (#550, decision `2026-12-08-headless-owner`); running sites counted
  through the update check (#528, `docs/privacy.md`).
- **Languages.** Spanish, Japanese, Korean and Chinese (Simplified, Traditional) UI text
  (#531, #530; decision `2026-12-08-five-locales`).
- **Reader.** One post-typography sheet (#521), CJK word counts (#542), math polish (#536),
  x-plumblog-version on every answer (#553); MCP serves every guide from a lazy module (#493).
- **Redirects and media.** Folder redirects `/category/*` to `/tag/*` (#486), loop refusal
  (#507), `media clean --orphans` (#500), `blog posts rerender` (#503).
- **Admin.** One motion system (#527, #515, decision `2026-12-08-admin-motion`); mobile speed
  (#552).
- **CI.** Six jobs (#525), `fresh` re-checks open PRs against main's tip (#523, decision
  `2026-12-08-fresh-check`), serial Worker starts (#543).

## 2026-12-07 (evening)

Done:
- **Updates.** Signed update pack and `blog update --verify` (#476, decision
  `2026-12-07-update-pack`); theme and plugin contract with id, version, api range and
  update URL (#474).
- **Media and posts.** Files over 20 MiB upload in parts (#453); a post's decoded text capped
  at 160 KiB (#481).
- **Spring.** Reading typography and contrast (#455), tag/series/archive pages as list or
  cloud (#462), footer credit and switches (#454).
- **Site.** Custom domain aliases, www and apex (#479); main menu takes pages and links
  (#483); default favicon is the plumblog logo (#459); `blog setup` picks the region (#446).
- **Guides and checks.** Start-here map, troubleshoot, domain, move (#465); code-length shrink
  is a note, lowered in a daily batch (#492); CLI tests got 5 to 6 times faster (#480, #482).

## 2026-12-07

Done:
- **Release.** v0.1.1 Alpha is out: https://github.com/joiha-steven/plumblog/releases/tag/v0.1.1.
  Signed and attested; a 0.1.0 `blog update --check` sees it. Release notes now use fixed groups
  (New, Improved, Fixed, Before you update, Known issues, For contributors), enforced by
  `scripts/check-changelog` (#444, decision `2026-12-07-release-notes-format`).
- **Features.**
  - Files beyond pictures, in four parts: Worker side (#431), admin (#438), posts with links and
    a `<video>` player (#442), backup and restore (#440). Closes the work of #286.
  - Photos cleaned in the browser, streamed to R2 by the Worker (#435).
  - Demo mode: read-only demo writer (#393), demo-bar plugin and sign-in hint (#394).
  - Anonymity: `blog deploy` turns logs and workers.dev off (#384); `blog media clean` with
    Worker routes, status, the CLI and its guide (#388, #395, #398, #401, #402).
  - Admin: Tags and Series in the sidebar with a tag filter (#429); tags in the reader menu
    (#434); first-run checklist (#425).
  - Phone admin: manifest shortcuts and an iOS Home Screen note (#414), comment badge (#415),
    Share on the Published toast (#416).
- **Speed.** Admin first load in one wave (#432); Settings paints without a round trip and
  scores 100 on mobile (#436). `blog backup` downloads 6 files at once (#422). By_lang writes no
  fallback listing rows (#386, migration 0028).
- **Fixes.** Safari time zones (#403), no screen stuck on its skeleton (#408), hover only with a
  pointer (#410), posts list dates (#411), demo-bar sentence (#413), "Still on" message (#390),
  media clean row counts and estimate (#423, #424).
- **Docs.** Install guide for people (#427); guides and ARCHITECTURE match main (#426); README
  story, screenshots and features (#399, #419, #428, #433, #441).
- **CI and checks.** WebKit job, required (#412, #421); one file per size-cap increase (#420);
  timing tests no longer depend on machine load (#439, #437); worker-test flakes (#430).
- **Demo.** Runs main cc397cf2 (v0.1.1 code) as version da818ed1.

Open:
- #405 Safari toolbar overlap on narrow screens (needs a real iPhone); #347 upload CPU on a real
  free-plan account; #229 Editor at 99 on mobile (fonts). Files over 20 MB need multipart upload
  (no issue yet).
- #286 is done but still open; mocks #381 and #392 are superseded and still open.

## 2026-12-06

Done:
- **Release.** v0.1.0 Alpha is out: https://github.com/joiha-steven/plumblog/releases/tag/v0.1.0.
  Signed with minisign; the notes come from CHANGELOG.
- **Features.**
  - Admin: a Cloudflare plan setting that says what each plan changes (#389).
  - Admin: one shared "?" help for every option in Settings (#391).
- **Fixes.**
  - CLI: one keep-alive HTTP agent per run (#387, #383).
- **Demo.** Runs main 4c55a1cd as version 7bfc3da4, with the plan profile (#389) and help (#391).

In progress:
- #384 deploy turns logs off; #386 and #390 D1 listing rows; #388 and #395 anonymity media
  clean; #393 and #394 demo mode; #396 README plan caps.
- Mocks waiting for the owner: #381, #392.

Open:
- #368 layout audit false positives; #347 upload CPU on a real free-plan account; #332 unread
  by_lang fallback rows; #302 worker test flakes under load; #286 non-image uploads; #229 admin
  speed on phones.

## 2026-12-05

Done:
- **Features.**
  - Anonymity mode: server and data rules (#369), admin switch and screens (#378).
  - Plan profile: a limits table by Cloudflare plan, detected by setup and deploy (#382).
  - Site time zone (#335).
  - Admin Stats screen (#327).
  - Admin post search (#322).
  - A post's language and its translations in the admin; one list row per translation group
    (#346, #353).
  - Translations readable at /<lang>/<slug> with multilang off (#354); language labels on rows,
    cards and the post page (#356).
  - Strict by_lang listings: only posts written in the page language (#334).
  - Webhooks ride the write batch; bounded daily upkeep (#323).
  - Demo content: a 50-post fictional workshop blog, with importer and test (#344, #361, #371,
    #373, #379).
- **Security.**
  - Auth hardening: re-auth for tokens, own re-auth key, known device, 90-day sessions (#324).
  - Limiter keys are HMACs under a secret outside D1, with rotation (#341).
  - GPS and XMP location stripped from every uploaded image (#336).
  - Backup leaves out sessions and sign-in limiter rows (#339).
  - Release signing key, public half (#380).
- **Fixes.**
  - One-address slug rule enforced in the write with multilang off (#358, #304).
  - A shape redirect stays in the edge cache only when its target exists (#375).
  - Autosave of a draft writes 19 D1 rows, not 33 (#377).
  - Webhook on a refused port: use port 443 (#337).
  - Reader polish (#329, #317) and admin polish (#330, #333, #364, #376, #359, #362).
  - One inline confirm for every admin question (#351).
  - Admin shell diet: draft store out of the shell, -1995 B gzip (#360).
- **CI and checks.**
  - The commit hook runs only quick steps; CI runs the rest (#331, #340).
  - Check fails on merge conflict markers (#352).
  - CI in five shards; limit-key starts its workers one at a time (#355).
  - Admin tests: failed DOM asserts stay small, one runner with a memory cap (#348, #367).
  - Flakes: admin-media retry button (#366); editor-load cap refits (#345, #372).
- **Docs.**
  - README: maintainer's story, three promises, works/not-yet table, screenshots (#363).
  - Stats drill on the demo and how to check it counts (#343).
  - README and CHANGELOG: anonymity mode is in 0.1.0 (#385).
- **Release.** 0.1 Alpha prep: CHANGELOG 0.1.0, Alpha release titles, release skill, Windows
  dry-run fix (#365).

## 2026-12-04

No merges.

## 2026-12-03

Done:
- **Features.**
  - Stats: nightly rollup, read API, MCP tools and `blog stats show` (#325).
  - Editor preview: POST /api/preview, editor wired to it (#319).
  - Post settings: an overlay that never moves the text (#320).
  - Admin: Installed and Settings tabs on Plugins and Appearance (#318).
  - Admin shell: plum-leaf mark, no title ring, no flash on page change, View blog (#321).
- **Fixes.**
  - Edge: https redirect, intended Cache-Control on cache hits, CSP, nosniff and HSTS, stats
    same-origin, webhook port 443 (#326).
  - Reader: math decimal comma, table header scope, back-to-top focus and shape, no load-time
    layout (#328).

## 2026-12-02

Done:
- **Multiple languages switch (#303).** Settings > Language: `multilang` off or `by_lang`. Off,
  the site has one language and no switcher; turning it on or off asks first and says what the
  reader will see. Concurrent saves with the switch off can clash on a slug: #304.
- **Final UI review after the redesign.** Every reader page and admin screen at 320 to 1440 px,
  light and dark, en and vi. 13 findings, all fixed:
  - Reader (#305): callouts styled, the theme toggle centred, list pictures above the text on
    phones, the gap where comments are closed, 44 px controls on touch.
  - Admin (#306, #307): equal bottom nav with a label-sized highlight, opaque popovers while they
    animate, skeletons visible in dark mode, sidebar on a 12 px inset, system log filters wrap,
    the toast no longer shifts the page, the find panel fits a phone.
  - Lessons went into the `ui-review` skill (#310).
- **Editor, plan A to D.**
  - Shortcuts in one table with a sheet (Mod-/), find and replace (#294).
  - Brackets and quotes wrap a selection and close themselves, IME-safe (#308).
  - Tidy on save: trailing spaces always, a list's bullets on Mod+S (#309).
  - Tables: Tab between cells, columns aligned in the code font, wide characters counted (#311).
  - Markdown marks fade off the caret's lines; an editor load budget of 175 KiB gzip (#312).
  - Focus mode keeps the title lit; wrapped list and quote lines hang under their text (#313).
  - The post's outline in the margin from 1200 px, no layout shift (#314).
  - A word goal per post, stored with the post (migration 0023, #315).
- **Demo.** Runs main 1583697a; migrations 0019 to 0023 applied; smoke check clean.

Open:
- #302 two tests that fail only on a busy machine; #304 slug clash on concurrent saves with
  multilang off; #286 non-image uploads; #251 draft saves write too many rows; #229 admin speed
  on phones; #274, #269.
- `guides/theme.md` lacks a section on the spring options `list_layout`, `width`, `list_images`.
- Timing flakes in reader layout tests under CI load: #317.

## 2026-12-01

Done:
- **Reader table of contents.** The spring TOC hangs from one 2px rule on the left; rows are
  flat nav items like the menu's, and the hovered or focused row lights its piece of the rule in
  the accent. Nested headings indent inside the rule. Second reader polish PR.
- **Two tabs on one new-post URL make one post (#259).** The flaky editor-sync test was an app
  race: a tab whose sync fired on text its local save had not stored yet (late sync start, slow
  storage) created a second post after the other tab's create, and a create between the other
  tab's answer and its draft move got a fresh `client_id`. Now no create is sent from a key that
  already moved, and the `client_id` is kept until the draft has moved. Both windows are forced
  in `sync.test.mjs` (failed before, pass after).
- **Empty media library (#282).** From 1100 px the details column of an empty library now says
  what it is for instead of standing blank; the first upload moves nothing (layout shift 0, was
  0.0015 from the drop hint below the empty state) and keeps the grid's width. Worker tests also
  measure a duplicate upload of a picture used in posts (its "used in" chips). ARCHITECTURE's
  list of what a reader request may write now names the seen marker and the edge cache entry.
- **Reader header and controls.** The spring header is one 64px row at every width, ruled off like
  the footer: name, search, light/dark, menu. The menu holds the index pages and a language
  submenu; it opens without JS. Every reader control now follows the admin design language
  (round icon keys, 10px buttons and fields, lift/sink/latched states, 16px popovers). First of
  the reader polish PRs.
- **Text column width for the spring theme.** Appearance > Style has a number field: the
  column in px, 480 to 1280 (default 608, the old Standard). A theme number option can now
  carry `css` and `sizes` with `{value}`, so images are requested at the column's width; the
  default page is byte-identical. Migration 0020 maps stored Narrow / Wide to 532 / 684 and
  drops Standard and invalid values. Where a wide column leaves no margin, the cover, list
  dates and sidenotes stay in the column (sidenotes inline). Decision
  `2026-12-01-number-drives-css-and-sizes`.
- **Analytics, part 2: collection (#233, merged).** The bundled `stats` plugin puts a cookieless
  beacon on each page; `POST /_pb/hit` and feed fetches write Analytics Engine points without
  wasm or D1, only while the plugin is on (R2 marker), with a daily salt in R2 for visitors.
- **Analytics, part 3: provisioning (#277).** While the `stats` plugin is on, `blog deploy` and
  `blog theme push` bind `STATS` to the dataset `plumblog_<site id>` (the Worker's marker, so a
  drill that restores the demo's backup still counts on its own); with it off a deploy is as
  before, and an unreadable plugin list stops the deploy before any change. A stray command-line
  argument is never echoed (it may be a secret). New `blog stats connect`: reads
  `STATS_READ_TOKEN` from the environment or `.env`, checks it with one SQL API `SHOW TABLES`, then
  stores it as a Worker secret; 401, 403 and no network each say what to do and store nothing,
  the token never shows. `blog guide analytics` says how to make the read-only token.
- **Slugs in any script (#245).** A Japanese, Russian or Arabic title or tag name keeps its letters
  in the URL (percent-encoded) instead of becoming `untitled`; Latin and Vietnamese still give
  plain a-z. Existing URLs are unchanged. The admin no longer gives up after five taken slugs: it
  tries a random tail. Decision `2026-12-01-slugs-in-any-script`.
- **Publishing radios grouped (#246).** The two radio rows sit 4 px apart (the panel's field rhythm)
  instead of 12 px; touch rows stay 44 px.
- **D1 daily limit has its own error (#252).** A refusal because the Free plan's daily row read or
  write limit is used up is 503 `store.daily_limit` with `Retry-After` and `resets_at`, and the admin
  says when to try again (reader's time zone). Matched on Cloudflare's documented text; the real
  error is not seen yet (drill step added to `throwaway-site`). Admin shell +145 B gzip.
- **Token create and passkey add are counted (#235).** `POST /api/auth/tokens` and both steps of
  adding a passkey (`register/options`, `register/verify`) now go through the same per-user write counter as `/api/v1`
  writes (300 a minute, the daily row budget; the owner's own session on its own minute row, no day
  cap): 429 `api.rate_limited` / `api.daily_write_limit`, shown in words on the account screen.
  Revoking a token is not counted and no longer rewrites an already revoked one.
- **Garbage Turnstile tokens cost nothing (#236).** A comment post whose token no browser could
  send (empty, over 2,048 characters, or not visible ASCII) is refused before the post lookup: 0 D1
  calls and no siteverify fetch (was 7 D1 calls and 1 fetch). A well-shaped random token still
  costs one siteverify call.
- **A repeated bad API token costs no database read (#237).** Each Worker instance remembers a
  token refused for good (unknown, revoked, expired) for a minute, by its hash. A valid token and a
  disabled user's token are never remembered, so revoking and re-enabling take effect at once.
  Many different made-up tokens still cost one read each.
- Also merged that day:
  - Spring tags as pills, the series line in the post meta (#295); related posts and pager like
    the list, flat page links (#298).
  - `list_images` finally shows covers in lists (#299); a Post list option with large and small
    card grids (#300).
  - Plugin picker chips when it wraps (#284).
  - Bundled `custom-css` and `custom-html` plugins, off and empty by default (#292).
  - CI: Worker tests in three shards balanced on measured time (#293); the comments D1-count test
    reads its own post's log line (#296).
  - The commit hook runs `scripts/check --fast`; the full suite runs in CI (#301).
  - Skills `ui-review`, `migration-drill`, `pm-review`; the work log is written by the PM only (#297).
- Open follow-ups:
  - Part 4: the read API (`GET /api/v1/stats`), the nightly rollup and the admin screen.
  - The drill in the `throwaway-site` skill: STATS on real Cloudflare, a real read-only token.

## 2026-11-30

Done:
- **Editor frame (Plan B, build step).** On an edit route the post is asked for beside `me`, and a
  3 KB chunk draws the editor read-only (same boxes as CodeMirror) until CodeMirror replaces it,
  keeping scroll and the clicked caret. Lighthouse numbers are in the PR.
- **API writes limited on the Free plan (#197).** A second drill showed Cloudflare's rate-limit
  binding never refuses on Free, even when wrangler deploys it. Writes are now counted in D1: 300 a
  minute and a daily budget of database rows per user, shared by all their tokens (`write_daily_rows`,
  default 25,000, a quarter of the Free allowance; each write reserves 40 rows up front; the owner's
  own session is not day-capped). A refusal writes 0 rows. Anonymous search is still not limited
  per minute on Free. Every write route and its protection is a generated table in ARCHITECTURE;
  one editor autosave writes 33 rows (#251). Follow-ups #235, #236, #237, #248.
- **Tag and series counters (#207).** `/tag` and `/series` (and `/<lang>/` forms) read at most 500
  counter rows per miss (was every tagged post of the language); footer Tags/Series links are exact.
  Counters kept by triggers (migration 0016) on every write path, healed by `blog` after migrations
  (10,000 tags and series: 43 read requests, 0 writes in steady state; wiped counters: 17,602
  counter rows, about twice that billed with their index). Real-D1 drill: `blog`'s one-request
  migration creates all 6 triggers; counts equal a recount after every write path.
- **Admin shell 798 B lighter (#254).** The picture calls (upload, sizes, originals) moved from
  the shell into a chunk loaded on first use (22,733 to 21,935 B gzip). If that chunk does not
  load: offline it is a dropped connection and Retry works once back; online a deploy renamed it,
  so the upload row, editor card, cover field and Make sizes say the admin was updated and offer
  a reload. One `waitSecs` in the shell reads `Retry-After` for both the retry and Settings.
- **Tags, series and redirects in the admin.** Posts > Tags and Series (rename, merge into another,
  delete; confirms say how many posts) and Settings > Redirects (list, add, edit, delete; a loop or a
  live post's address refused in words). New API: `.../{id}/usage`, `.../{id}/merge`, redirect paging,
  `redirect.loop`; a tag or series address change now leaves redirects like an author's. Fixed the D1
  spelling of `/<lang>/author/x` (cut one character short). No per-row tag counts until #207.
- **Site icon and social image fields (#217).** Settings > General has both: an address, "Choose from Media", a light/dark icon preview and a 1.91:1 card preview, the shared rule shown inline. `PUT /api/v1/settings/site_icon` and `site_image` now refuse bad values (400 `input.invalid`), by the same predicate the reader uses, moved to `crates/model`; one JSON file of cases is run by the Rust and admin tests.
- **Post fields in the editor.** The settings panel sets tags (search, create, remove), series,
  cover image and excerpt without the CLI. They are saved with the text: local draft first, then
  autosave (draft) or Update (live post). Review fixes: a tag is picked by its name, never by its
  slug (C++ no longer attaches C, a Russian name no longer a Japanese one); a held address offers `-2`; the editor's
  post read decides an unknown excerpt flag and stores it; the excerpt stops at 1,000 characters;
  a save refused for a deleted series, cover or tag names the field.
- **Daily upload limit in the admin.** `GET /api/v1/media/usage` (owner and writer), a "Daily
  upload limit" field with today's use in Settings > General, plain messages when an upload or
  the "make sizes" run hits the cap, and one retry of a write after `Retry-After` when the
  per-minute limit refuses it.
- **Smaller MathML (#160).** Runs of upright letters are one `<mi>`; 41 formulas on the demo
  post go from 506 to 415 elements, rendering unchanged (Firefox pixel-identical).
- **Installed themes and plugins in Settings (option B, part 1).** Appearance lists the themes and Plugins lists every bundled plugin with version, translated description and author; the API and MCP lists carry the same (`?lang=`). Three sample plugins (`reading-progress`, `back-to-top`, `external-links`) and a plugin-writing guide (`guides/plugin-writing.md`). Part 2 (choosing the active theme in the admin, with the deploy smoke check following the choice) is next.
- **Spring post list (audit 12, 21).** Dates stay on one line at every width (the column fits
  the longest date); title and excerpt share both edges, phones included. Pinned by a browser test.
- **PNG icons (#216).** The admin draws `/apple-touch-icon.png` (180, on the theme plate) and `/icon-192.png`, `/icon-512.png` on a canvas when Settings opens or a title or Appearance save changes the mark, and uploads them (`PUT /api/v1/site/icons/{size}`, owner). The reader links and serves each only while its stored inputs hash is current (about 5 us per render); stale is today's SVG-only output. CLI-only sites get them after the owner opens Settings once.
- **Tags by display name.** `GET /api/v1/tags` and "All tags" order tags by name with
  Vietnamese collation and numbers by value (stored `tags.sort_key`, migration 0015); `blog` recomputes
  keys after migrations and writes only stale ones (10,000-tag dry run: 10,000 written, rerun 0).
- **Admin sidebar sub-items.** Drafts / Scheduled / Published (Trash while it has posts) with
  counts and up to 8 recent, frequent tags under Posts, "All tags" (now the Tags screen), tag filter `?tag=`; filter row
  counts below 1100 px. Status counts now capped at 1000 per status, new `GET /api/v1/tags/top`,
  both with bounded reads pinned by tests.
- **Webhook secret rotation (#210).** Settings > Webhooks has "New secret" on each webhook: it asks first, says the receiver rejects deliveries until the new secret is pasted there, then shows the new secret once with Copy. API `POST /api/v1/webhooks/{id}/secret` and MCP `webhook_rotate_secret`, owner only. No overlap: the old secret stops at once; queued deliveries go out signed with the new one.
- **Webhooks show their last delivery (#209).** Settings > Webhooks says, per webhook, what the latest delivery was, when it was queued, and whether it was delivered, is waiting, will retry or was given up, with the reason in words. One D1 read, one delivery row per webhook; the payload and secret never leave the server.
- **Reader gaps closed (#191, #193, #194, #203, #206).** Readers now get:
  - A language switcher, and a "not translated yet" page that shows the original.
  - An automatic table of contents.
  - Author pages and a byline.
  - A site icon (tab and maskable drawings), a manifest and a default social image.
  - Tag, series and archive index pages linked from the footer, and related posts.
  - Renamed posts and authors keep their old URLs: chains up to 5 hops, edge-cached deterministic redirects, and the query kept on every redirect.

  Core comment anchors `#comments` and `#c<N>` are reserved. Every other theme id contains `_`, which `blog theme check` enforces.
- Open follow-ups:
  - Design audit items 12 (date column width) and 21 (title balance) are not started.

## 2026-11-30

Done:
- **Analytics, collection (part 2 of 6).** Bundled plugin `stats` (off by default) puts an
  895 B gzip beacon at the end of reader pages (Do Not Track and GPC respected by default); `POST
  /_pb/hit` is answered in `entry.mjs` without wasm or D1 and writes to Analytics Engine; the daily
  salt is an R2 object (`stats/salt/<day>`, created by a conditional put, Cache API in front),
  never in a backup. Feed GETs count readers by user agent. Bundling a plugin no longer adds D1
  reads per page (theme and plugin options are one read). Migration 0013 adds `stats_daily`.
  Open: provisioning, rollup (deletes old salts), read API, admin screen.
- **Stats off means off.** The hit and the feed count check the R2 marker `plugins/on/stats`
  (kept 60 s, in the same Cache API entry as the day's salt, so one lookup answers both) before
  any salt work or write; the plugin route writes a marker for every plugin, `blog deploy` and
  `blog restore` reconcile them from D1. New plugin.toml `requires = ["STATS"]`: without the
  binding no beacon, and the admin row asks for a redeploy. Worst hit 10 subrequests (9 for a
  day's first hit).

## 2026-11-29

Done:
- **Highlight and underline.** `==text==`, `=={green}text==`, `=={pink}text==`, `++text++`;
  editor button with three color pots, `/` menu, Shift+Mod+H and Mod+U; spring draws them flat in
  writer, hand-drawn in book and magazine. Open: `scripts/admin-dev` fails on main, its mock build
  is over the 35 KiB shell budget (37.8 KiB) before this change.
- **First production deploy done (#23 closed).** The demo at https://demo-plumblog.stevensdesk.com
  runs main. Backup (928 rows, 246 files) and a restore drill passed on a throwaway site (deleted
  after); README "deploy your own" dry read passed. Final Lighthouse, 3 runs per page: desktop 100
  on all 8 pages; mobile 100 on homes, tag and search, series 99-100, image posts 94-98 (#175);
  a11y and best practices 100; CLS at most 0.005; observed LCP 0.34-0.78 s.
- **Default theme renamed `minimal` -> `spring` (#184).** Migration 0009 copies saved options; the
  demo kept its colours, checked before and after the deploy.
- **Speed.**
  - Cron gate: idle runs 1-3 ms (#157).
  - Search results cached at the edge: median 1 ms, none over 10 ms (#165).
  - Cold render stays at ~40-55 ms, recorded as a decision (#163, #124 closed).
  - Cover image loads before fonts (#173).
  - Mobile Lighthouse is 100 except the three image-heavy posts (94-98), a simulation artefact; observed LCP under 1 s (#175).
- **Images.**
  - AVIF/WebP sizes made in the browser (#142, #162).
  - `<picture>` for body images and covers (#156, #158).
  - "Make sizes" for old pictures (#164).
  - Library picker in the editor (#167).
  - Own-width size for small originals (#174); in-browser AVIF done (#13 closed).
  - Admin media tiles (#166, #172).
- **Safety.**
  - Users API guards (#139).
  - Atomic restore reset (#117).
  - Setup language fix (#127).
  - Theme tag smoke check (#118).
  - Theme push carries fonts (#153, #110 verified on a throwaway site).
  - A killed `blog` run no longer blocks the folder (#200): `.blog-deploy.lock` is an OS file
    lock the kernel frees when a run ends however it ends; a held lock refuses, naming the
    holder's pid, host, start and command. Network drives may ignore it: one machine per folder.
    Windows is unverified until the first release run tests it; older `blog` versions refuse a
    folder with the file (CHANGELOG.md).
- **CI and checks.**
  - Two CI shards, ~11 min (#169, #170).
  - Machine-wide check lock (#155).
  - Flaky route tests fixed (#171); load-proof timing test (#176, #119 closed).
  - `main` is branch-protected: PRs need a green `check`.
- **Docs.**
  - README, guides and GitHub About rewritten, plain and honest (#178).
  - AGENTS.md: public repo, demo and landing rules; this work log (#185).
  - Skills `deploy-demo`, `reader-lighthouse` (#177), `throwaway-site`, `land-pr` (#182);
    `scripts/drill-teardown` refuses non-drill names and non-loopback API overrides (#183).
- **Public repo hygiene.** No secret locations in the repo, PRs or issues; 23 old texts scrubbed.

In progress:
- Day-long cron check on the demo (ends about 22:00 UTC); summary goes in the next entry.

Open:
- #179 comments can't be approved (bug).
- #180 webhooks can't be created.
- #181 restore doesn't bring back media.
- #168 lower the CI test cap once shard times settle.
- #160 MathML DOM size (optional).
- README: say that a site folder outside the repo deploys with `--bundle`.
- Logo and social preview image: the owner is making them; then README screenshots and a small
  "how it runs" diagram.
