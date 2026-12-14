# Overview, principles, platform and code layout

## Product

A multilingual blog engine, written in Rust, that runs entirely on the Cloudflare free plan.
The person running a blog is expected to have their own AI agent: they clone the repo, give the
agent a Cloudflare API token, and the agent sets up, writes, translates, themes and maintains.

- Open source: the plumblog source code is AGPL-3.0-only. Themes are not covered: the bundled `spring` theme is MIT (`themes/spring/assets/license.txt`, since a theme folder holds only the files `blog theme check` allows), and users' own themes, plugins and content are theirs. `NOTICE` says so; `LICENSE` stays the verbatim AGPL text, so GitHub and license scanners still detect AGPL-3.0.
- One install serves one blog.
- Git holds code, default themes and guides. It never holds a user's data. Updating means
  `git pull` + `blog deploy`; a user never edits a tracked file, so a pull never conflicts.

## Principles (each one is enforced by `scripts/check` where a machine can check it)

0. **Reading and writing come first.** Every screen is judged first by how well it reads (or how good it feels to write in), then by UI/UX polish (rules: `docs/design.md`).
1. **Lightest and simplest that works.** Fixed budgets, see Budgets. New dependency needs a `# why` line in the workspace `Cargo.toml`.
2. **Fast and smooth.** PageSpeed 100 on mobile and desktop for every default theme, no layout shift, short motion that stops under `prefers-reduced-motion` (rules: `docs/design.md`).
3. **English everywhere** in the repo: code, comments, paths, file names, guides. Only `locales/` and each theme's `locales/` hold other languages. Comments say why, not what.
4. **Built for AI operators.** If an AI agent can do a job by following a guide, plumblog ships a guide, not a feature.
5. **No drifting docs.** Fixed list of Markdown files (see Documentation). Anything a machine can generate from code is generated.
6. **Heavy work happens off the Worker.** The browser (admin) or the user's machine (CLI) does expensive work; the Worker validates, stores and serves.
7. **No hard-coded text.** Every user-facing string, English included, lives in a locale file (`locales/` for core and admin, the theme's own locale files for theme text). Code and templates only reference keys. Locale files: TOML sections nest keys; a plural message is a table of CLDR forms (`{ one = "{count} post", other = "{count} posts" }`) chosen by the `count` argument, with exactly the
   forms the language needs; `{name}` arguments are filled as plain text and escaped by the template layer; a missing key falls back to English, then shows the key itself. Rust names keys only with `key!("literal")` (the `Key` type has a private field and Rust lookups take `Key`; only the theme runtime may pass template strings); keys built at runtime, like month names, are listed as literals in
   full. In templates `t` may only be called directly, and a key built at runtime (`t("a_" ~ x)`) declares every value in `{# i18n: a_one a_two #}` on the line above. `scripts/check` fails on a used or declared key missing from `en.toml`, an undeclared dynamic key, `t` used as a value, a non-literal `key!`, a message missing or extra in another language, or wrong plural forms. Each render returns
   the keys found in no language; the Worker logs them as `i18n.missing_key` in its own log, not the system log, which never writes per page view. Locale file names are lowercase language tags (`es`, `zh-hans`, `zh-hant`, as `is_lang` takes them). The wasm embeds the reader text of `en` and `vi` only; every other language's reader text (core minus the admin and CLI sections, the default theme's
   locale file, each bundled plugin's) is one static asset, `/_i18n/reader.json`, which `theme_runtime::prepare` fetches until the isolate has it (early requests each fetch their own: decision `2026-12-14-no-cross-request-wait`); a page in a language beyond those is not cacheable until it has loaded and the theme has its text (a pushed theme built before the asset came keeps its parse and is
   rebuilt once, as soon as the asset is in; an installed one is read from R2 again), while en and vi pages cache whatever its state, and the pre-render job waits only when the site has such a language, logging why on each run it waits. A missing, oversized, non-UTF-8 or invalid asset is final for the isolate (logged once, never fetched again); a network failure is logged once and retried on the
   next request. The admin's own text is built into its bundle and is unaffected. A requested language matches the nearest available one (`plumblog_i18n::best_match`): case-insensitive, `_` as `-`, an exact tag, else subtags dropped one at a time (`es-419` is `es`); Chinese goes by script, else region (`hant`, `tw`, `hk`, `mo` pick `zh-hant`, any other `zh` picks `zh-hans`), with no fallback
   between the two scripts (a missing key in one falls to English).
8. **No hard-coded layout.** Core produces data and semantic content; every reader-facing page structure (what appears, where, in which order) is defined by the theme's templates. Core ships no reader HTML layout of its own beyond the default theme.
9. **Small core, extensible edges.** Core contains only what a working blog needs. Themes and declarative plugins add the rest (see Plugins and options); complex needs use the API and webhooks from outside. The audit of what else could move is `docs/decisions/2026-12-10-core-audit.md`.
10. **Short files, short functions.** Every line is written and maintained by an AI, which edits long code worse. Production files at most 800 lines (Rust and TS/JS; tests and generated files excluded), TS/JS functions at most 150 (Rust: clippy `too_many_lines`). What was over when the rule came in is listed in `tools/code-length.txt` and may never grow past its number; a shrink is only a note,
    and the PM's daily PR lowers stale numbers in one `--write` batch, so PRs do not conflict on the list (`scripts/check-code-length`; decisions `2026-12-07-code-length`, `2026-12-07-code-length-list-batch`).

## Platform

| Need | Cloudflare service | Notes |
|---|---|---|
| Public site, admin API, MCP | One Worker (Rust, `workers-rs`, wasm) | 10 ms CPU per request on free plan |
| Posts, users, settings, sessions | D1 | FTS5 for search |
| Images, theme bundles, installed packages (`packages/`), internal state (`_plumblog/`: the release cache, the package update cache) | R2 | Backup copies `packages/` and the media sweeps read `media/` only, so `_plumblog/` is neither backed up nor swept |
| Admin JS/CSS, default theme assets | Workers static assets | |
| Rendered pages | Cache API | Cache keys include a site content version that every publish bumps, so no purge calls. Content writes (migration 0039, Storage) bump through triggers; site-row writes
  (plugin set, restore, CLI settings) bump explicitly in the same statement; a due scheduled post sends one request per isolate past the cache to publish it, and while a failed publish backs off (10
  s) pages keep coming from cache. Cloudflare docs only promise working cache operations on custom domains; behaviour on `*.workers.dev` is unconfirmed and must be measured (issue #8). The blog works
  either way: without cache every view is rendered (measured locally in workerd: about 0.06 ms wasm CPU per page with sample content; a cache hit costs about the same, so the cache mainly saves D1
  reads). Each response says `x-plumblog-cache: hit|miss|bypass`; a failing cache is bypassed, never an error. Free plan: cache calls share the 50-per-request subrequest budget |
| Scheduled jobs | One Cron Trigger, `*/10 * * * *` | `crates/worker` `jobs::run` dispatches by scheduled time (UTC): every run publishes due posts (publishing flips the status only: `published_at`
  stays the time the writer chose, however late the run or request, so archives and feeds keep that order; at most 14, the rest 10 min later, so the run fits the 50-subrequest cap; it is the backstop:
  `site.next_due_at`, the earliest scheduled time kept by triggers, is read with the content version, and the first reader request past it skips the page cache and publishes in the wasm before it
  reads the version, `pages/due.rs`, retried at most every 10 s per isolate when it fails), then sends due webhook deliveries in what is left, then pre-renders reader pages into R2 and deletes retired
  ones in what is left after that (R2 page store, below); the 03:10 run also prunes the system log, old deliveries (each a bounded delete repeated while full: 3 x 2,000 log rows, 3 x 1,000 deliveries)
  and expired sessions (1,000 a day, oldest first; they are refused at sign-in already, this only bounds the table) and deletes visitor salts older than today, checks installed themes' update indexes
  (right after that upkeep, at most 17 calls of its own so the pre-render below cannot starve it; `package_updates::daily`; Theme and plugin packages), aborts media uploads in parts left unfinished
  for 24 hours (last, after the pre-render, in the subrequests it left, at most 8 uploads of 6 calls each, so the pre-render keeps its budget and a busy pre-render only delays the cleanup a day;
  `media_upload::cleanup`; docs/decisions/2026-12-07-chunked-upload.md), then the once-a-day update check (last, best effort, outside the hand count except one read of the anonymity setting; anonymity
  mode skips the check; admin updater below), and the runs of 00:20-01:29 roll up finished stats days (Analytics). Each job is independent; a failure goes to the Worker log and to the admin's System
  log as a `job.run` row with an error code (`jobs::record_failure`; only on failure, so a quiet day leaves no row; one D1 call, counted in the job's budget). The daily update check
  (`update.daily_check`, GitHub unreachable or a bug in its module) writes its row only when the run's hand count has a call left: its own calls are the JS module's and are not counted, so it is not
  lapped, and a run that spent the cap loses the check and its row for the day. A media upload whose cleanup step fails (row delete, item lookup, R2 head or delete) is counted, and the run writes one
  `media.uploads` row with the count; a refused abort is not a failure (a merged upload has no parts to abort). The JS entry gates every run (`entry.mjs` `due`): it loads the wasm only for the daily
  slot, the stats rollup window (00:20-01:29, only once `STATS_READ_TOKEN` is set; the gate still makes its one D1 query, so the notice job knows whether a comment notice is due, and the wasm then
  checks the plugin and the missing days with one more), a due scheduled post, a due webhook delivery, or a missing `pages/<id>/.done-v<cv><tag>` marker (pre-render or cleanup unfinished), found with
  one D1 query and one R2 head (`webhooks::GATE_SUBREQUESTS`, reserved out of the run's 50; none on the daily run), and on any failure (a `console.warn`); each run logs `cron.gate idle` or `cron.gate
  due <reasons>` with its calls (`crongate.test.mjs`). The same D1 query reads the `weekly-backup` plugin's switch and its state (the internal setting `weekly_backup`); in a run where the wasm does
  not run, the gate `import()`s `backup-run.mjs` only while a backup is under way, to stop one when the plugin is off, or to start one (after 03:20 UTC, 7 UTC days after the last good one, not on the
  day one was abandoned). It runs in JS without the wasm, at most 40 subrequests a run with the gate's, and logs `cron.backup <why> calls=N`: dump in parts, verify, manifest, retention, resumable
  across runs (decision `2026-12-10-weekly-backup`; `backup-dump.test.mjs`, `backup-life.test.mjs`). Subrequest budgets are held by tests, not by hand: test builds log each job's `counted` against its
  `budgeted` (`job.subrequests <job> counted=.. budgeted=..`, `crates/worker/src/subrequests.rs`). `r2cron.test.mjs` and `subreq.test.mjs` fire every cron run at a fixed scheduled time (never the
  clock, which is daily between 03:10 and 03:19 UTC), seed worst cases, and hold each job to counted <= budgeted <= 50 and each whole run too (the gate's logged calls added, at most its reserve);
  counted == budgeted is asserted where a job counts exactly what it calls: publishing (5 calls a run however many posts: the due read, the webhook list, the URL settings, one batch that publishes and
  queues, its `job.run` entry), deliveries (3 per delivery), and the retention, prune and sessions jobs (each counts its passes, at most `RETENTION_USED`, `PRUNE_USED`, `SESSIONS_USED`), while
  pre-render (cleanup counted inside it) is held to counted <= budgeted only. `subreq-guard.test.mjs` reads the source text: every `*_JOB` constant in `crates/worker/src` must be passed to
  `subrequests::lap` in `jobs.rs` (or listed as counted inside another job), and each lapped job needs a worker-test calling `assertWithinBudget(jobRuns(w, "<job>"), "<job>")`. A new job: end it with
  `lap`, return what it used, add its test. It cannot tell whether that test seeds a real worst case. Every `blog deploy` sets this cron through the API (`deploy::CRON`; a test checks this row and
  `tools/wrangler.dev.toml` agree) |
| Spam protection | Turnstile | Login after failures, comments |
| Analytics | Workers Analytics Engine (raw events, three months) + D1 daily rollup | Built in (section Analytics); not Cloudflare Web Analytics |

Free-plan rules that shape the design:
- Markdown is rendered to HTML **on save**, stored, and cached. Reading a post never parses Markdown. A renderer change reaches saved posts through `blog posts rerender` (`crates/cli/src/rerender.rs`, docs/decisions/2026-12-08-posts-rerender.md): the CLI renders each post's Markdown with the same code the Worker saves with (`plumblog_markdown::stored`), refuses unless the site serves its release,
  and writes only rows whose HTML, table of contents, counts, automatic excerpt or search text differ, by compare-and-set on the version, without a new version, date, revision, feed entry or webhook; at most half the plan's daily D1 writes a run, then the next run carries on.
- Password hashing uses WebCrypto PBKDF2 (argon2 in wasm exceeds 10 ms).
- No per-view database writes.
- Plan profile (docs/decisions/2026-12-06-plan-profile.md): `plumblog_model::plan` holds the one table of what differs between the Workers Free and Paid plans (D1 day, write and upload caps, upload size, subrequests, pre-render posts, rate limits, sign-in cap). The site setting `cloudflare_plan` (`free`, or paid) picks the row; each `blog deploy` upload asks for a CPU limit,
  which only Workers Paid takes, and stores the answer with `cloudflare_plan_detected`, which only the CLI writes; with no answer the free row is the fallback (decision 2026-12-14-plan-probe). Everything below that names a free-plan number is the free row; the paid row is in the table.
- Write budget: D1 Free allows 100,000 rows written a day, shared by every write (sign-in, comments, the system log, edits). A tag merge writes, per post carrying the source tag: 1 (version bump) + 4 for each new link of a listed post (row and `post_tags_tag` entry, plus the counter trigger of migration 0016 raising the target's `tag_counts` row and its `tag_counts_lang` entry; a post that already
  has the target adds none) + 1 for the cascaded delete of the old link (its counter decrement matches nothing: the source's counter rows go by cascade first, 1 row each), plus the tag row and 2 redirect rows per language. Measured as the summed `meta.rows_written` of the batch (test builds log it as `d1.batch ... rows_written=`; `tools/worker-test/merge-cost.test.mjs`, which holds the numbers to
  a bound): 0 posts 1 row, 100 posts 528, 2,000 posts 10,408 (2,000 on 1,600 of them without the target, in two languages; 366 and 7,206 before the counters), so 5.2 rows a post and about 10% of the day's quota for 2,000 posts (about 9 such merges a day alone). Local D1 counts a new link's index entry but only one row for each deleted link, and so does billed D1: in PR #247's real-D1 drill,
  deleting 5 `post_tags` rows (with their `post_tags_tag` entries) billed 5, and local D1 matched real D1 on every statement measured there. Past the daily cap D1 refuses the writes, so the merge fails whole with 503 `store.daily_limit` (the admin says the free database quota is used up and when to try again) and works again after the quota resets; a merge is never half done. A tag on 10,000 posts
  would cost about 52,000 rows (52%), so merge such a tag on a quiet day.
- Site-language changes (`crates/worker/src/api/v1/lang_guard.rs`, decision 2026-12-09-language-change-guard): before a `site_lang`/`site_languages`/`multilang` save (PUT or DELETE, so the admin, API tokens and MCP) that adds or drops a listed language, or flips `multilang`, the Worker works out an upper bound of the D1 rows the 0019 settings triggers will write, from counters and index passes
  (one entry per published post, plus the tag links of an added language: about 4 reads per post, 60,000 on a 15,000-post site, 1.2% of the Free day's reads; never the post rows themselves or the listing rows): per post of the language being added `8 + 3 x tags per post` (measured 14.5 billed at 3 tags, 22.3 at 6), per listing row of a dropped language `2 + tags per post` (measured 3.9, 6.5), `5 +
  6 x tags per post` (measured 20.9 at 3 tags) per published post outside the main language (any language, listed or not) when fallback rows are built or deleted (multilang off or on, or a new main language while off), and a frozen language listed again from its dirty groups (`listing_dirty`, all its rows when that set is not trusted), plus counter rows and 100 slack; tags per post come from the
  default language's counters (3 when none) and, for an added language, its own tag links, whichever is higher. It refuses before any write, 429 `settings.languages_over_d1` when the bound passes 90% of `api::D1_FREE_DAILY_ROWS` (100,000) (`api::lang_guard::DAY_ALLOWANCE_PCT`, 90% of the day) minus today's `rate_counts.day_rows` of every caller (the Worker cannot read the account's real D1 use, so
  this is an upper bound of what is left; every caller, the owner's session included), and 429 `settings.languages_over_budget` when it passes what is left of a day-capped caller's `write_daily_rows`; an allowed change by such a caller reserves its bound in one conditional update, traded for its real rows by `settle_writes`. Both carry `estimated_rows`, `limit_rows`, `left_rows`, and
  `resets_at`/`Retry-After` only when the change fits in a whole day; the admin's text says to try after the reset or to move the site to Workers Paid. Each is logged as `api.limit_refused` with the numbers, at most once a minute per caller. So on a Free site, on an empty day and at 3 tags per post, adding a language works up to about 5,200 posts in it, dropping one up to about 17,000, flipping
  `multilang` up to about 3,900 posts outside the main language; a Paid site is held to the Free day too (no plan detection). The bound is coarse on purpose (about 1.2x what D1 billed for an add, far above it for a flip of a site whose groups all have a main-language post): the exact estimator it replaced was 3,400 lines. Checked at 2,000, 8,500 and 15,000 posts in
  `tools/worker-test/lang-guard*.test.mjs`.
- Daily limit refused (issue #252): when D1 says the Free plan's daily row read or write limit is used up, the Worker answers 503 `store.daily_limit` (not 500 `store.failed`) with `Retry-After` (seconds to the next 00:00 UTC, 1 to 86 400) and `resets_at` (ms, same shape as `media.daily_quota`); MCP tool errors carry the code and `resets_at` too. The match is on Cloudflare's documented text, `free
  tier daily row read|write` (no apostrophe, so a curly one cannot break it), case-insensitive, anywhere in the message (`d1::daily_limit`), because no numeric code or prefix is documented ([errors](https://developers.cloudflare.com/d1/observability/debug-d1/), [reset](https://developers.cloudflare.com/d1/platform/pricing/)). The real error has not been seen: the `throwaway-site` drill captures
  it. Only the Worker log line with the request id records it (the system log is in D1, which refuses). The admin says the free database quota is used up, nothing changed, and when to try again in the reader's time zone (`ui.ts` `errorHint` for the generic failure text and `limitText` for screens with their own wording, after their field and network branches: editor autosave, publish, uploads and
  cover, lists, media upload and usage, users, webhooks, settings and home screen icons, options, comments, tag create, merge-target search, and the account page's tokens, password and passkeys through `auth/screens.ts` `message()`); a picture-size backfill stops the run on it, as it does on the upload quota. Test builds fake it with the header `x-test-d1-daily-limit: read|write` (feature
  `contract-tests` and the `/__contract` variable).

## Code layout

One crate per module, each with a small public API, so a module can be fixed, upgraded or replaced without touching the others. Dependencies only point down the list; `scripts/check` enforces the allowed graph.

```
crates/model      shared types, ids, errors, permissions table, the plugin server contract's serde wire types; no I/O
crates/strip-wasm the admin's browser copy of the location scrub (`image_strip`) as a tiny wasm module; not linked into the Worker
crates/markdown   Markdown -> HTML, TOC, excerpt, heading ids (pulldown-cmark + own extensions)
crates/comments   reader comments: types, limits, status and moderation rules, the pure gate parts, the view model handed to themes; no I/O (docs/decisions/2026-12-09-comments-module.md)
crates/i18n       locale files, lookup, plural rules
crates/auth       password scheme, passkey verification, sessions, roles; crypto behind a trait
crates/syslog     system log event types and the logging interface
crates/cache      cache rules with no I/O: page keys, `Cache-Control`/`ETag` per response kind, who may be stored, 304 matching; the worker keeps the Cache API, R2 and D1 adapters
crates/store      storage traits (posts, users, media, settings, log...) + in-memory impl for tests
crates/webhook    outgoing webhooks: payloads, signing, secret sealing, URL guard, retries; no I/O
crates/mail       outgoing email messages: the owner's comment digest from locale keys, the address rule; no I/O (docs/architecture/mail.md)
crates/release    release files: minisign parsing, SHA256SUMS, the update pack; no I/O, no crypto backend
crates/typography typography engine: a theme's declaration and the page language to CSS variables, `@font-face` rules and preloads, a profile for the admin editor and readability findings; sets and the token schema are data in `typography/`; no I/O
crates/render     theme runtime: minijinja templates, template data, theme/plugin options
crates/worker     the only server crate with I/O: routes per feature (pages, api, mcp, media, cron), D1/R2/cache adapters, and still the request rules next to that I/O (post save, media cleanup, language budget); moving those into a pure crate is planned for 0.2
crates/cli        the `blog` binary: setup, deploy, content and theme commands, guides
guides/           AI guides, embedded into `blog guide` and exposed over MCP
locales/          core and admin UI strings, one TOML file per language
migrations/       D1 SQL, forward-only, numbered
themes/           default themes
plugins/          default plugins (declarative, see Plugins and options)
.claude/skills/   agent skills for workflows repeated 3+ times
web/admin         admin frontend
scripts/check     the one check, full in CI; the pre-commit hook runs `--fast`, quick rules and the touched crates only (docs/decisions/2026-12-05-light-local-check.md); runs queue on a machine-wide lock, scripts/check-lock
```

Each feature (posts, media, auth, search, comments, webhooks, feeds...) is a module with the same shape: types in `model`, logic in its own crate or module, storage behind a `store` trait, one route module in `worker`. Logic never calls D1, R2 or `fetch` directly, so every module is testable without Cloudflare.

Users do not need Rust: releases ship the built Worker and `blog` binaries for macOS, Linux and Windows. Only contributors compile.
