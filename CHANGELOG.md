# Changelog

What changed in each release, written for people who run a plumblog. New work goes under
Unreleased. When a release is cut, that section gets the version as its heading and is copied
into the GitHub release notes (`.claude/skills/release/SKILL.md`).

## Unreleased

## 0.1.1 Alpha

New in this release:

- Files beyond pictures (#286: #431, #438, #442, #440). The media library now takes PDFs, Word, Excel and PowerPoint files, ZIP, 7z and RAR archives, MP4 and WebM videos, PSD and SVG, and plain text or CSV. Text is capped at 5 MB, everything else at 20 MB. Every file is checked by its content, not its name: a file that is not what it claims, or any HTML, script or program, is refused. Files download as attachments and never run on your site. In a post, a file shows as a link with its type and size, and a video plays in a player that loads nothing until the reader presses play. Under anonymity mode only pictures and text can be uploaded, because the other types can carry a name or a place that can't be removed. `blog backup` and `blog restore` copy files like any image, and `blog media clean` leaves them alone and counts them as kept.
- Photos are cleaned in your browser before upload (#435). The admin strips location data from a picture on your own device, then sends it straight to storage. Uploads cost the Worker about the same whatever the photo's size. If the browser can't do it, the upload goes the old way and the server cleans it.
- Tags and Series have their own places in the admin's sidebar, and Posts has a tag filter, with counts and sorting (#429).
- You can put tags you pick in the reader's main menu, from Settings > Appearance (#434).
- New owners see a short first-run checklist on Posts (#425).
- The admin loads faster on a phone. Its first screen comes in one wave (#432), and Settings now scores 100 on Lighthouse mobile (#436).
- A step-by-step install guide for people, from making a Cloudflare account to your own domain, with or without an AI helping: [docs/install.md](docs/install.md) (#427).

- Update note: migration 0031 adds a `kind` column to the media table. Every existing item becomes a picture, and nothing else changes.

- Update note: migration 0028 rewrites the post-list rows once. On a large multilingual site (several thousand posts in three languages) on the free plan, that can take more than one day of D1 writes, so it may finish on the next day's retry. After it, publishing a post in a multilingual site writes fewer rows, and turning "one language" off or on is checked against the day's write limit before anything changes.

- The login `demo` is now reserved for demo sites. If any user on your site (writer or owner) is named `demo`, rename them before updating. A writer named `demo` cannot sign in after the update and its API tokens are refused; an owner named `demo` cannot finish an owner reset under that name. Nobody can take or change to that name.

- Demo mode (#393, #394): set the Worker secret `DEMO_MODE` to `1` and the writer `demo` can read the whole admin but never change anything, and sees sample values instead of real secrets. The bundled `demo-bar` plugin adds a thin bar of demo links to the reader, and `DEMO_PASSWORD` prints the demo sign-in under the sign-in form.

- Anonymity mode now has a cleanup for older images: `blog media clean` (#388, #395, #398, #401, #402). Run it in the site's folder after you turn the mode on. It prints an estimate and stops. Add `--yes` to go ahead. It backs up first, gives each older image a new file and name, rewrites every post, revision, comment and setting that used the old one, waits about 2 minutes, then deletes the old files. When a daily limit is hit it stops, and the same command picks up the next day. Settings shows how many images still hold hidden data. The guide is `blog guide media-clean`. Old image URLs answer 404 after a clean.
- `blog media clean` also prints the database rows each batch really read and wrote, with a total (#423), and its estimate now counts what a commit reads, so it is never below the real number (#424).
- While anonymity mode is on, `blog deploy` turns off Cloudflare's Workers Logs, traces and Logpush. With a custom domain that already serves the site, it also turns off the `workers.dev` address. Without a domain, `workers.dev` stays on and the deploy says so. If a step fails, the deploy still stands and the command exits with an error. Run it again to repair (#384).
- `blog backup` downloads up to 6 media files at once instead of one by one (#422).
- Settings has a Cloudflare block where you pick Free or Paid and see what each plan changes (#389).
- Every option in Settings has a "?" button with a short explanation and a link to the matching guide (#391).
- Turning "multiple languages" off, when the day's database writes can't cover it, now says "Still on" beside the switch instead of a generic message (#390).
- Admin on a phone: the manifest gets an id and two long-press shortcuts, New post and Comments. On iOS Safari, in a browser tab, a card explains how to add the admin to the Home Screen. It shows once per device (#414). The installed app's icon shows the number of comments waiting (#415). After a post goes live, the "Published" toast has a Share button, or Copy link where the browser has no share sheet (#416).
- Admin fixes: Settings no longer sits on its loading skeleton in Safari, which rejected time zones such as `CST6CDT` (#403). No other screen stays loading when a call fails: people, posts lists, the side navigation and early settings now show an error or a fallback (#408). Hover styles apply only where a pointer can hover, so buttons no longer look stuck after a tap on a phone (#410). In the posts list the date no longer runs under the language chips (#411).
- The `demo-bar` sentence now shows whole or not at all, instead of being cut off at some widths (#413).

Known missing or limited:

- Files over 20 MB, and videos longer than that allows. There is no multipart upload yet, so host long videos elsewhere and paste the link.
- The Editor screen scores 99 on Lighthouse mobile, held back by font loading (#229).

For contributors: size caps now grow by adding one file in `budgets/` (#420), and the admin is tested in WebKit in CI (#412, #421). Two timing tests no longer fail when CI is busy (#439).

## 0.1.0 Alpha

The first release. plumblog runs a real blog on your own Cloudflare account, on the free plan.
It is an alpha: expect rough edges, read these notes before each update, and keep backups.

What is in it:

- Writing in the browser: posts and pages in Markdown with a toolbar, drafts, scheduled posts,
  tags, series, and drag-and-drop images, resized in your browser before upload.
- Sign-in with a password or a passkey. Invite other people as writers or owners.
- Posts in several languages, linked to each other for search engines. One switch in Settings
  decides whether readers pick a language or see every post once.
- One theme, `spring`, with light and dark modes, that you can copy and change.
- Search, RSS, Atom and JSON feeds, redirects for old links, and a system log in the admin.
- Reader comments with a Turnstile spam check, moderated in the admin.
- Webhooks, created in Settings, each with a signing secret shown once.
- Plugins in Settings: your own CSS, HTML or scripts, cookieless statistics with a Stats screen
  in the admin, a reading-progress bar, back-to-top, and a mark on outside links.
- An HTTP API, an MCP server and the `blog` command, so an AI agent can set up, write and run
  the blog. `blog guide` prints the guides it reads.
- `blog backup` and `blog restore` for the database and the images. `blog deploy` backs up
  first and goes back to the previous version by itself if the new one fails its check.
- Privacy that is always on: location data (GPS) is removed from every uploaded image, and the
  sign-in limiter stores keyed hashes (HMAC) instead of IP addresses.
- `blog update` downloads a signed release and checks it before it replaces anything.
- Anonymity mode, one switch in Settings for the owner: no sign-in history is kept, the log keeps 7 days,
  the site runs in UTC and shows dates as a day only, and uploaded images lose their metadata and get
  a random name. Switching it on clears what the site already holds of these. Images uploaded before
  you switch it on keep their data until a cleanup command lands in 0.1.x.

Known missing or limited:

- Cleaning up images uploaded before you switch anonymity mode on. They keep their metadata until
  a cleanup command lands in 0.1.x.
- Only one bundled theme. There is no import button: an AI follows `blog guide import` to move a
  WordPress, Ghost, Hugo, Jekyll or Zola blog.
- Daily caps keep the free plan from running out (issue #197). One user's API tokens
  together (an AI agent, a script), and each other writer, can write about 25,000 database rows
  a day (one post save is about 40), so a big import takes several days. Your own signed-in
  session as the owner has no daily cap. Uploads stop at about 2 GB a
  day for the whole site. You can change both in Settings (`write_daily_rows`,
  `upload_daily_bytes`).
- Setup needs a terminal and a Cloudflare API token.
- A `blog` built from source before this release refuses a folder that holds
  `.blog-deploy.lock` (#200): install this version, or delete `.blog-deploy.lock` once.
