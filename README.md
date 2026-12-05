# plumblog

A blog that runs on your own Cloudflare account, on the free plan. Posts live in Cloudflare's
database (D1), images in its storage (R2), and the site itself is one Worker written in Rust.
You can write in the browser, or let an AI agent run the blog for you through the `blog`
command and the API.

**Live demo:** https://demo-plumblog.stevensdesk.com

## What works today

- Writing in the browser: posts and pages in Markdown, with a toolbar, drafts, scheduled
  posts, tags, series, and drag-and-drop images (resized for you).
- Sign-in with a password or a passkey; inviting other people as writers or owners.
- Posts in several languages, linked to each other for search engines. With the language setting on, a reader picks a language and sees only the posts written in it (lists, tags, search and the archive); a post that is not translated yet simply is not there, and its page offers no link to the other languages. With it off, the site is in one language and shows every post once.
- One theme, `spring`, with light and dark modes; you can copy it and make your own.
- Search, RSS/Atom/JSON feeds, redirects for old links, a system log in the admin.
- Reader comments (Turnstile check), moderated in the admin; one Settings switch turns them off.
- Webhooks: the admin (Settings > Webhooks) creates them and shows each signing secret once.
- An HTTP API and an MCP server, so an AI client can read and write the blog.
- Backups of the database and the images to your computer, and restoring the database.
- Plugins (Settings > Plugins): your own CSS, HTML or scripts (they run for every visitor, you included), cookieless statistics (visitors, views, how far people read; `blog stats connect`, checked on the demo), a reading-progress bar, back-to-top, and a mark on outside links.

## What doesn't work yet

- **No release is published.** You build plumblog from this repo (steps below).
- Limits on Cloudflare's free plan (issue #197): its per-minute limiter does nothing there, so each user's writes, all of their API tokens together (and a writer's own sessions), are capped in the database at 300 a minute and 25 000 rows a day (a post save is about 40; a quarter of the free allowance; a big import takes days; a new token does not reset it); uploads stop at about 2 GB a day. Not capped: your own signed-in owner session per day (it has its own 300 a minute, apart from your tokens, so an agent at the limit never blocks your saves) and visitor searches (answered from cache when repeated). Four or more busy users together can still use up the day's writes, and the site then saves nothing until 00:00 UTC: revoke a token you think has leaked.

## Deploy your own

You need a Cloudflare account (free plan is enough), and on your computer:
[Rust](https://rustup.rs), [Node.js](https://nodejs.org) 22 or newer, and git.

1. Get the code and build the `blog` command:
   ```sh
   git clone https://github.com/joiha-steven/plumblog.git
   cd plumblog
   cargo install --path crates/cli --locked
   ```
2. Create a Cloudflare API token. This prints exactly which permissions to pick:
   ```sh
   blog guide token
   ```
   Copy `.env.example` to `.env` and put the token (and your account id) in it. Git ignores
   `.env`. Then check it:
   ```sh
   blog setup --check-token
   ```
3. Create the blog on Cloudflare (database, image storage, Worker, secrets, spam check). Add
   `--domain blog.example.com` to use your own domain. It prints the site address and a
   one-time setup code.
   ```sh
   blog setup
   ```
4. Build and put the site online. The first build takes a few minutes.
   ```sh
   blog deploy --build
   ```
5. Open `<your site>/admin/setup`, enter the setup code, and create your account.

Run every `blog` command in this folder. Its records (`site.local.toml`) and database backups
(`backups/`) are ignored by git; your posts never live in the repo.

To update later: `git pull`, `cargo install --path crates/cli --locked`, `blog deploy --build`.
Every deploy backs up first and goes back to the previous version by itself if the new one
fails its check.

## Next

- `blog guide` lists the guides; `blog guide <topic>` prints one (setup, write, theme,
  backup, import, export, connect an AI client over MCP, ...). They are written for an AI
  agent, so you can hand them to yours.
- `blog --help` lists every command.
- To change plumblog itself, start with `AGENTS.md` and `docs/ARCHITECTURE.md`. The one check
  is `scripts/check` (it also needs `jq`).

## License

The plumblog source code is AGPL-3.0-only. Themes are not covered: the bundled `spring` theme is MIT (`themes/spring/assets/license.txt`), and your own themes, plugins and posts are yours. Details: `NOTICE`.
