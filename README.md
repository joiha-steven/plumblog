# plumblog

![status: alpha](https://img.shields.io/badge/status-alpha-orange) ![license: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue)

I've run WordPress blogs for more than ten years, several at a time, and somewhere along the way I started spending more evenings on servers than on writing. A plugin update would break the theme, then a PHP update would break the plugin. I never stopped worrying that someone would get in. So I built plumblog.

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/hero-dark.webp"><img src=".github/readme/hero-light.webp" alt="The demo blog, Marrow &amp; Quill: its front page in a desktop browser, with posts in English and Chinese and language labels, and a post on a phone." width="100%"></picture>

plumblog runs your whole blog on Cloudflare, in your own account. There's no other server and no other service.

- **$0 to run.** It fits Cloudflare's free plan, and one command, `blog setup`, creates every piece.
- **Fast by default.** Lighthouse gives the demo 100 on desktop and 98 to 100 on mobile, with no layout shift.
- **Let an AI run it.** It can deploy, write, publish, and build themes and plugins, over MCP, the `blog` command or the API.
- **Stay anonymous.** One switch in Settings turns on anonymity mode: no sign-in history, the log kept for 7 days, every date in UTC and shown as a day only, and uploaded images stripped of their metadata and renamed. Images uploaded before you switch it on keep their data until a cleanup command lands in 0.1.x. GPS data is always stripped, and sign-in limits store keyed hashes, not IP addresses.
- **Keep your data.** It sits in your own account. `blog backup` copies it to your computer, posts export as Markdown, and the code is AGPL-3.0.

**Live demo:** https://demo-plumblog.stevensdesk.com, a made-up workshop blog in English with some posts in Japanese, Vietnamese, Portuguese and Chinese. plumblog is still an alpha, so expect rough edges and keep backups.

## All on Cloudflare

- **Workers** serve every page, the admin and the API from the Cloudflare data center closest to each reader.
- **D1**, Cloudflare's database, holds your posts, settings and accounts.
- **R2** holds your images and pages rendered ahead of time.
- **Cron Triggers** wake the blog every 10 minutes to publish scheduled posts and send webhooks.
- **Turnstile** stops bots on comments, and on sign-in after a few wrong passwords.
- **Your own domain** gets free HTTPS if its DNS is on Cloudflare. Without one, you get a `workers.dev` address.

You don't rent a machine or patch PHP and an operating system, and nobody backs up a database box by hand. The free plan allows 100,000 Worker requests a day (every page view and every image counts), 5 GB of database and 10 GB of images. If you outgrow it, Workers Paid starts at $5 a month. plumblog keeps your writes inside the plan's daily limit: API tokens and other writers can save about 25,000 database rows a day (one post save is about 40), so a big import takes a few days. Your own signed-in session has no daily cap, uploads stop at about 2 GB a day for the whole site, and you can change both caps in Settings. Details: [guides/site.md](guides/site.md#settings) and issue [#197](https://github.com/joiha-steven/plumblog/issues/197).

<picture><source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset=".github/readme/runtime-narrow-dark.svg"><source media="(max-width: 600px)" srcset=".github/readme/runtime-narrow-light.svg"><source media="(prefers-color-scheme: dark)" srcset=".github/readme/runtime-dark.svg"><img src=".github/readme/runtime-light.svg" alt="How plumblog runs. Readers, the admin and an AI agent talk to one Worker on your Cloudflare account. The Worker keeps posts in D1, images in R2 and visit events in Analytics Engine. The blog command on your computer deploys and backs up through the Cloudflare API." width="100%"></picture>

## Fast by default

- Lighthouse 12 on four demo pages (December 6, 2026): performance 100 on desktop and 98 to 100 on mobile. Accessibility, best practices and SEO are 100, and layout shift (CLS) is 0 on every page.
- Home, the feed and the newest posts are rendered ahead of time into R2, and other pages are cached after their first view. A stored page takes about 2 ms to serve. Rendering one takes 40 to 130 ms.
- A page is 93 to 138 KB over the wire, fonts and images included. The HTML is 15 to 20 KB, and the JavaScript is 18 KB in four small files, with no framework.
- Images are resized in your browser when you upload them, to AVIF with WebP as a fallback, from 480 to 2400 px wide. Pages get `srcset`, width and height, and lazy loading.
- The fonts (Inter and JetBrains Mono) are served from your own site and split by alphabet, so a page downloads only the letters it uses.

## Build on it

- **HTTP API** under `/api/v1/`, with scoped tokens. `blog guide api` prints every route, generated from the code.
- **MCP server** at `<your site>/mcp`, so an AI client can read and write the blog: [guides/connect.md](guides/connect.md).
- **`blog` command** for setup, deploys, backups, restores, updates, themes, plugins, tokens and stats. `blog --help` lists it all.
- **Themes** are folders of [MiniJinja](https://github.com/mitsuhiko/minijinja) templates (Jinja syntax), CSS and locale files. `blog theme dev` previews one with sample posts: [guides/theme.md](guides/theme.md).
- **Plugins** add HTML to theme slots, plus CSS and JavaScript that run in the reader's browser, never on the server: [guides/plugin-writing.md](guides/plugin-writing.md).
- **Webhooks** tell your own service when a post is published, updated or deleted, signed with HMAC-SHA256: [guides/plugin.md](guides/plugin.md).

To change plumblog itself, start with [AGENTS.md](AGENTS.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). The code is small Rust crates, and only `worker` touches the network and the database. The one check is `scripts/check` (it also needs `jq`).

<picture><source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset=".github/readme/code-map-narrow-dark.svg"><source media="(max-width: 600px)" srcset=".github/readme/code-map-narrow-light.svg"><source media="(prefers-color-scheme: dark)" srcset=".github/readme/code-map-dark.svg"><img src=".github/readme/code-map-light.svg" alt="How the code is laid out. Ten Rust crates, each using only the ones below it, with worker as the only crate that does I/O. Beside them: the admin in web/admin, the spring theme, plugins, locales, migrations and guides for AI agents." width="100%"></picture>

## What works today

- Write in the browser: Markdown, drafts, scheduled posts, tags, series, drag-and-drop images (resized for you)
- Sign in with a password or a passkey, invite other writers
- Posts in several languages, linked to each other for search engines
- One theme, `spring`, light and dark, that you can copy and change
- Search, RSS/Atom/JSON feeds, comments with a spam check, webhooks, cookieless stats
- Anonymity mode, one switch in Settings (owner only): no sign-in history, a 7-day log, UTC dates shown as a day, images stripped and renamed on upload
- Backup and restore (database and images), export, and deploys that roll back by themselves if the new version fails
- **Not yet:** ready-made downloads (until 0.1.0 is published you build from source, below), a second bundled theme, a cleanup of images uploaded before you switch anonymity mode on, and a one-click installer (you need a terminal)

## Install

You need a Cloudflare account (free is enough), [Rust](https://rustup.rs), [Node.js](https://nodejs.org) 22 or newer, and git.

```sh
git clone https://github.com/joiha-steven/plumblog.git && cd plumblog
cargo install --path crates/cli --locked   # builds the `blog` command
blog guide token                           # says which Cloudflare API token to make
cp .env.example .env                       # put the token and your account id in .env
blog setup --check-token
blog setup                                 # database, image storage, Worker (add --domain blog.example.com for your own domain)
blog deploy --build                        # the first build takes a few minutes
```

`blog setup` prints your site address and a one-time code. Open `<your site>/admin/setup`, enter the code and create your account.

Run every `blog` command in this folder. Your site records and backups stay here, git ignores them, and your posts never live in the repo. To update: `git pull`, `cargo install --path crates/cli --locked`, `blog deploy --build`. Every deploy backs up first.

## Coming from WordPress?

There's no import button yet. Hand your AI the import guide (`blog guide import`). It reads your WordPress export file, uploads the images, turns the HTML into Markdown, keeps your slugs, and adds redirects for the old links. plumblog has tags but no categories, so your categories become tags. Ghost, Hugo, Jekyll and Zola work the same way. [CHANGELOG.md](CHANGELOG.md) says what changed in each release, and bugs and ideas go in [issues](https://github.com/joiha-steven/plumblog/issues).

## License

The plumblog source code is AGPL-3.0-only. Themes are not covered: the bundled `spring` theme is MIT (`themes/spring/assets/license.txt`), and your own themes, plugins and posts are yours. Details: `NOTICE`.
