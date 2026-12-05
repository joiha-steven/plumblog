# plumblog

![status: alpha](https://img.shields.io/badge/status-alpha-orange) ![license: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue)

I've run WordPress blogs for more than ten years, several at a time, and somewhere along the way I started spending more evenings on servers than on writing. A plugin update would break the theme, then a PHP update would break the plugin. I never stopped worrying that someone would get in. So I built plumblog.

plumblog runs your whole blog on Cloudflare, in your own account. There's no other server and no other service. Each piece does one job:

- **Workers** serve every page, the admin and the API from the Cloudflare data center closest to each reader.
- **D1**, Cloudflare's database, holds your posts, settings and accounts.
- **R2** holds your images and pages rendered ahead of time.
- **Cron Triggers** wake the blog every 10 minutes to publish scheduled posts and send webhooks.
- **Turnstile** stops bots on comments, and on sign-in after a few wrong passwords.
- **Your own domain** gets free HTTPS if its DNS is on Cloudflare. Without one, you get a `workers.dev` address.

You don't rent a machine or patch PHP and an operating system, and nobody backs up a database box by hand. `blog setup` creates every piece in one go, `blog deploy` puts the site online, and on the free plan it costs $0.

The free plan allows 100,000 Worker requests a day (every page view and every image counts), 5 GB of database and 10 GB of images. If you outgrow it, Workers Paid starts at $5 a month. plumblog keeps your writes inside the plan's daily limit: API tokens and other writers can save about 25,000 database rows a day (one post save is about 40), so a big import takes a few days. Your own signed-in session has no daily cap, uploads stop at about 2 GB a day for the whole site, and you can change both caps in Settings. Details: [guides/site.md](guides/site.md#settings) and issue [#197](https://github.com/joiha-steven/plumblog/issues/197).

<picture><source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset=".github/readme/runtime-narrow-dark.svg"><source media="(max-width: 600px)" srcset=".github/readme/runtime-narrow-light.svg"><source media="(prefers-color-scheme: dark)" srcset=".github/readme/runtime-dark.svg"><img src=".github/readme/runtime-light.svg" alt="How plumblog runs. Readers, the admin and an AI agent talk to one Worker on your Cloudflare account. The Worker keeps posts in D1, images in R2 and visit events in Analytics Engine. The blog command on your computer deploys and backs up through the Cloudflare API." width="100%"></picture>

- **Run it with an AI.** An agent can deploy the site, write and publish posts, and build themes and plugins, through the MCP server, the `blog` command or the HTTP API. The [guides](guides/) are written for it.
- **Stay anonymous.** An anonymity mode is coming in 0.1.x. Already on today: GPS data is stripped from every upload, and the sign-in limiter stores keyed hashes (HMAC), not IP addresses.
- **Own your data.** It lives in your account. `blog backup` copies the database and images to your computer, the export guide turns each post into a Markdown file, and the code is AGPL-3.0.

**Live demo:** https://demo-plumblog.stevensdesk.com. It's a made-up workshop blog in English, with some posts in Japanese, Vietnamese, Portuguese and Chinese. plumblog is still an alpha, so expect rough edges and keep backups.

<img src="docs/images/reader-home.webp" alt="The demo's front page, with language labels on a translated post" width="49%"> <img src="docs/images/admin-posts.webp" alt="The admin's post list with the demo's posts, each with its languages" width="49%">

| Works today? | |
|---|---|
| yes | Write in the browser: Markdown, drafts, scheduled posts, tags, series, drag-and-drop images (resized for you) |
| yes | Sign in with a password or a passkey, invite other writers |
| yes | Posts in several languages, linked to each other for search engines |
| yes | One theme, `spring`, light and dark, that you can copy and change |
| yes | Search, RSS/Atom/JSON feeds, comments with a spam check, webhooks, cookieless stats |
| yes | HTTP API, MCP server, `blog` command |
| yes | Backup and restore (database and images), export, and deploys that roll back by themselves if the new version fails |
| **not yet** | Anonymity mode (coming in 0.1.x) |
| **not yet** | Ready-made downloads: until 0.1.0 is published you build from source, below |
| **not yet** | A second bundled theme, or a one-click installer (you need a terminal) |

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

There's no import button yet. Hand your AI the import guide (`blog guide import`). It reads your WordPress export file, uploads the images, turns the HTML into Markdown, keeps your slugs, and adds redirects for the old links. plumblog has tags but no categories, so your categories become tags. Ghost, Hugo, Jekyll and Zola work the same way.

## How it's built

The code is a stack of small Rust crates. Only `worker` talks to the network and the database, so the rest can be tested without Cloudflare.

<picture><source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset=".github/readme/code-map-narrow-dark.svg"><source media="(max-width: 600px)" srcset=".github/readme/code-map-narrow-light.svg"><source media="(prefers-color-scheme: dark)" srcset=".github/readme/code-map-dark.svg"><img src=".github/readme/code-map-light.svg" alt="How the code is laid out. Ten Rust crates, each using only the ones below it, with worker as the only crate that does I/O. Beside them: the admin in web/admin, the spring theme, plugins, locales, migrations and guides for AI agents." width="100%"></picture>

## Links

- `blog guide` lists every guide (setup, writing, themes, plugins, backup, import, export, connecting an AI over MCP). `blog --help` lists every command.
- [CHANGELOG.md](CHANGELOG.md) says what changed in each release.
- To work on plumblog itself, start with [AGENTS.md](AGENTS.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). The one check is `scripts/check` (it also needs `jq`).
- Bugs and ideas: [issues](https://github.com/joiha-steven/plumblog/issues).

## License

The plumblog source code is AGPL-3.0-only. Themes are not covered: the bundled `spring` theme is MIT (`themes/spring/assets/license.txt`), and your own themes, plugins and posts are yours. Details: `NOTICE`.
