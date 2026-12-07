# Changelog

What changed in each release, written for people who run a plumblog. New work goes under
Unreleased, in the right group. When a release is cut, that section gets the version as its
heading and becomes the GitHub release notes (`.claude/skills/release/SKILL.md`).

Each release uses these groups, in this order, and leaves out the empty ones:

- `### New`: things you could not do before.
- `### Improved`: things that work better, faster or more clearly.
- `### Fixed`: bugs, each said as what you saw before and what happens now.
- `### Before you update`: anything an update asks of you, such as a long migration or a renamed login.
- `### Known issues`: what is missing or limited, and what to do meanwhile.
- `### For theme and plugin authors`: every change to what a theme or plugin may use or must declare. Nothing in that contract changes without a line here.
- `### For contributors`: changes to the repo, the tests or the tools.

Write for the owner, in plain American English: short sentences, one change per bullet, the
issue or PR number at the end, numbers instead of adjectives, no dashes as punctuation and no
semicolons. `scripts/check-changelog` checks the groups and the punctuation.

## Unreleased

### New

- Redirect a whole old folder at once. In Settings > Redirects, an old address ending in `/*` covers every missing page under it. `/category/*` to `/tag/*` sends `/category/news` to `/tag/news`, and `/shop/*` to `/` sends the whole folder to your home page. Your pages and exact redirects still come first. A site can have 50 folder redirects (#450).
- The main menu can hold pages and links, not just tags. Put About, a few tags and your GitHub in the order you want, up to 8 items, in Settings > Appearance. A page that you unpublish or delete drops out of the menu by itself (#449).
- Show your tag, series and archive pages as a cloud: names are set larger the more posts they hold. Tags and series are mixed in an order that stays the same, and years stay newest first. It is off until you pick Cloud under Appearance, Options (#462).

### Improved

- Menus, search, side notes and page changes on the default theme now move the same way. Panels slide up into place in 180 milliseconds and color changes take 120 milliseconds. Menus and search no longer fade in (#515).
- On a site in several languages, post titles in the previous and next links and in related posts now say which language they are in. Screen readers read a Japanese title in a Japanese voice, and Chinese and Japanese titles get their own line breaking (#461).
- A blog without its own icon now shows the plumblog logo in browser tabs and on home screens, instead of the first letter of its name. The home screen versions work right away, with no visit to Settings. Your own site icon still wins (#459).
- Post text reads better in the default theme. Highlights leave room for stacked accents, your underline no longer looks like a link, nested lists indent clearly, and inline code follows the size of its line (#521).

### Fixed

- An exact redirect and a folder redirect could send visitors around in a circle, like `/c` to `/a/x` next to `/a/*` to `/c`. Each was checked only against its own kind. Now Settings, the API and MCP refuse the one that would close the circle, in either order (#502).
- Highlight and underline now work in Japanese, Chinese and Korean text. Before, the `==` and `++` marks showed on the page unless there was a space around them. A post you already published changes after your next edit to it (#490).
- Long posts were refused once the whole request passed 160 KB. Import tools that escape every accented letter made a Vietnamese post hit that with far less text. Now the limit is 160 KB of the post's own text, however it is sent. A longer one gets a clear message in the editor with its size and the limit, and the editor stops sending it until you shorten it. Your text stays on your device (#447).
- Safari left root signs, integral signs and tall brackets out of formulas. They show now (#521).
- Post lists and feeds printed math as its source code. A simple formula now reads as text and a complex one as an ellipsis. Old posts update at their next save (#521).
- A long formula made the whole page scroll sideways on a phone. It now scrolls on its own line (#521).
- Table columns you aligned right or center stayed left. Aligned equations and cases lined up wrong. Both are fixed (#521).

### Before you update

- If you set your own site icon, open Settings once after the update so its home screen icons are drawn again (#459).
- The menu setting is now `site_menu`. Your current tag menu keeps working with nothing to do, and the first save in Settings > Appearance moves it over. Scripts that write `site_menu_tags` should write `site_menu` instead: once `site_menu` is saved, `site_menu_tags` is ignored (#449).
- Theme authors: each `site.nav` item now also has `kind` (`tag`, `page` or `link`) and `rel` (`noopener` on a link to another site, else empty). Print `rel` when it is set. You never need `kind` to draw the menu (#449).
- If you made your own theme, `blog theme push` refuses it until its `theme.toml` has `id`, `version` and `api`. The theme already on your site keeps working. Run `blog theme check` on its folder and add what it names (#456).

### For theme and plugin authors

- `theme.toml` and `plugin.toml` now need three fields, and `blog theme check` and `blog plugin check` refuse a package without them. `id` is your name and the package name, like `jane/paper`. `version` is a full version number like `1.2.0`, raised every time you ship a change. `api` says which versions of the theme and plugin rules it follows, like `api = { min = 1, max = 1 }`. Today's rules are version 1. `blog guide contract` lists every rule. Themes you already pushed keep working (#456).
- A package can add `update_url`, an HTTPS address where it will announce new versions. Without one, your blog never checks that package for updates (#456).
- `theme.toml` can name core stylesheets. `core_css = ["motion"]` gives your theme the same timings, page cross-fade and reduced motion support as every other theme that asks for it. It is optional, and the contract stays at version 1 (#498).
- `blog theme check` now points out durations and easings typed straight into a stylesheet. It is an error for a theme that uses the motion sheet and a warning for any other. You can still set your own `--dur`, `--ease` and `--state` values (#515).
- New core sheet `text`. Add it to `core_css` and set `--ty-*` values. `blog theme check` then refuses a theme that sets text sizes, leading, tracking or underlines on the same elements (#521).

### For contributors

- Every release now ships a signed update pack (`plumblog-update-vX.Y.Z.blob` and `.json`). It is what the coming one-click update in the admin installs. `blog update --verify <folder>` checks a downloaded release offline: the signature, every file and the pack.

## 0.1.1 Alpha

Your media library now takes files, not just pictures. This release also adds demo mode, a
cleanup for older images under anonymity mode, and a faster admin on phones.

### New

- Upload files, not just pictures. The media library takes PDFs, Word, Excel and PowerPoint files, ZIP, 7z and RAR archives, MP4 and WebM videos, PSD and SVG, and plain text or CSV. Text files can be up to 5 MB and everything else up to 20 MB. In a post, a file shows as a link with its type and size. A video plays in its own player and loads nothing until the reader presses play. `blog backup` and `blog restore` copy files the same way they copy pictures (#286: #431, #438, #442, #440).
- Files are checked by what is inside them, not by their name. A file that is not what it says it is gets refused, and so does any HTML, script or program. Files always download as attachments and never run on your site (#431).
- Tags and Series each have a screen in the admin's sidebar, with counts and sorting. The Posts list can be filtered by tag (#429).
- Pick tags to show in your site's main menu, in Settings > Appearance (#434).
- A short checklist on Posts walks a new owner through the first steps (#425).
- Demo mode. Set the Worker secret `DEMO_MODE` to `1` and the writer `demo` can open every screen of the admin but can't change anything. Real secrets show as sample values. The bundled `demo-bar` plugin adds a thin bar of demo links to your site, and `DEMO_PASSWORD` shows the demo sign-in under the sign-in form (#393, #394).
- `blog media clean` removes hidden data from images you uploaded before turning on anonymity mode. Run it in the site's folder. It prints an estimate and stops, and `--yes` goes ahead. It backs up first, gives each image a new file and name, and updates every post, revision, comment and setting that used the old one. About 2 minutes later it deletes the old files. If it hits a daily limit, it stops, and the same command picks up the next day. Settings shows how many images still hold hidden data. Old image links answer 404 after a clean. Read `blog guide media-clean` first (#388, #395, #398, #401, #402).
- Settings has a Cloudflare section where you pick Free or Paid and see what each plan changes (#389).
- Every option in Settings has a "?" button with a short explanation and a link to its guide (#391).
- The admin works better as a phone app. Long-press its icon for New post or Comments. In Safari on an iPhone, a card shows once per device and explains how to add the admin to your Home Screen. The icon shows how many comments are waiting. After you publish, the "Published" message has a Share button, or Copy link if your browser can't share (#414, #415, #416).
- A step-by-step install guide, from making a Cloudflare account to using your own domain, with or without an AI helping: [docs/install.md](docs/install.md) (#427).

### Improved

- Photos are cleaned in your browser before they upload. Location data comes off on your own device, and the photo goes straight to storage, so a big photo costs the server about the same as a small one. If your browser can't do this, the upload works the old way and the server cleans it (#435).
- The admin loads faster on a phone. The first screen arrives in one round of requests (#432), and Settings now scores 100 on Lighthouse mobile (#436).
- With anonymity mode on, `blog deploy` turns off Cloudflare's Workers Logs, traces and Logpush. If a custom domain already serves your site, it also turns off the `workers.dev` address. Without a custom domain, `workers.dev` stays on and the deploy tells you. If one of these steps fails, the new version still stays live, the command exits with an error, and running it again finishes the job (#384).
- `blog backup` downloads up to 6 media files at a time instead of one (#422).
- `blog media clean` prints the database rows each batch actually read and wrote, plus a total (#423). Its estimate now counts everything a batch reads, so it never comes in under the real number (#424).

### Fixed

- Settings got stuck on its loading screen in Safari when the site's time zone was one Safari rejects, such as `CST6CDT`. It loads now (#403).
- Some screens stayed on their loading state forever when a request failed. People, the post lists, the side menu and early settings now show an error or a fallback (#408).
- Buttons looked stuck after a tap on a phone. Hover styles now apply only where there is a mouse or trackpad (#410).
- In the Posts list, the date ran under the language labels. It doesn't anymore (#411).
- The `demo-bar` sentence was cut off at some screen widths. It now shows in full or not at all (#413).
- Turning off "multiple languages" when the day's database writes couldn't cover it showed a generic error. It now says "Still on" next to the switch (#390).

### Before you update

- Migration 0031 adds a `kind` column to the media table. Every existing item becomes a picture. Nothing else changes.
- Migration 0028 rewrites the post list once. On a large multilingual site (several thousand posts in three languages) on the free plan, that can use more than a day of D1 writes, so it may finish on the next day's retry. After that, publishing a post on a multilingual site writes fewer rows, and turning "one language" on or off is checked against the day's write limit before anything changes.
- The login `demo` is now reserved for demo sites. If anyone on your site, writer or owner, uses the login `demo`, rename them before you update. Otherwise a writer named `demo` can't sign in and their API tokens stop working, and an owner named `demo` can't finish an owner reset under that name.
- With anonymity mode on, only pictures and text files can be uploaded. Other file types can carry a name or a place that can't be removed.

### Known issues

- Files over 20 MB can't be uploaded yet, because there is no multipart upload. Host long videos somewhere else and paste the link.
- The Editor scores 99 on Lighthouse mobile, held back by font loading (#229).

### For contributors

- Size caps now grow by adding one file in `budgets/` (#420).
- CI tests the admin in WebKit (#412, #421).
- Two timing tests no longer fail when CI is busy (#439).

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
