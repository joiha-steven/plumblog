# Changelog

What changed in each release, written for people who run a plumblog. New work goes under
Unreleased. When a release is cut, that section gets the version as its heading and is copied
into the GitHub release notes (`.claude/skills/release/SKILL.md`).

## Unreleased

- Update note: migration 0028 rewrites the post-list rows once. On a large multilingual site (several thousand posts in three languages) on the free plan, that can take more than one day of D1 writes, so it may finish on the next day's retry. After it, publishing a post in a multilingual site writes fewer rows, and turning "one language" off or on is checked against the day's write limit before anything changes.

- The login `demo` is now reserved for demo sites. If any user on your site (writer or owner) is named `demo`, rename them before updating. A writer named `demo` cannot sign in after the update and its API tokens are refused; an owner named `demo` cannot finish an owner reset under that name. Nobody can take or change to that name.

- Demo mode: set the Worker secret `DEMO_MODE` to `1` and the writer `demo` can read the whole admin but never change anything, and sees sample values instead of real secrets. The bundled `demo-bar` plugin adds a thin bar of demo links to the reader, and `DEMO_PASSWORD` prints the demo sign-in under the sign-in form.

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
