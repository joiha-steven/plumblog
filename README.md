# plumblog

![status: alpha](https://img.shields.io/badge/status-alpha-orange) ![license: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue)

I've run WordPress blogs for more than ten years, several at a time. Somewhere along the way I started spending more evenings on servers than on writing. Hosting to pay for and patch. A plugin update that broke the theme, then a PHP update that broke the plugin. And always the worry that tonight's the night someone gets in. I got tired of it, so I built plumblog.

plumblog is a blog that runs on your own Cloudflare account, on the free plan. There's no server for you to look after.

**If you want an AI to run it**, it can do the whole job: deploy the site, write and publish posts, build themes and plugins. It talks to the blog through an MCP server, the `blog` command and the HTTP API, and the [guides](guides/) are written for it to read.

**If you want to stay anonymous**, there's an anonymity mode on the way in 0.1.x. Two things are already on for everyone: GPS location is stripped from every image you upload, and the sign-in limiter stores keyed hashes (HMAC), not your visitors' IP addresses.

**If you want to own your data**, it already lives in your own account. `blog backup` copies the database and images to your computer, the export guide turns each post into a plain Markdown file, and the code is AGPL-3.0, so it stays open.

**Live demo:** https://demo-plumblog.stevensdesk.com. It's a made-up workshop blog in English, with some posts in Japanese, Vietnamese, Portuguese and Chinese.

<img src="docs/images/reader-home.webp" alt="The demo's front page, with language labels on a translated post" width="49%"> <img src="docs/images/admin-posts.webp" alt="The admin's post list with the demo's posts, each with its languages" width="49%">

It's an alpha. The demo runs on it, but you'll hit rough edges, so keep backups.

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

To stay inside the free plan, API tokens and other writers can save about 25,000 database rows a day (one post save is about 40), so a big import takes a few days. Your own signed-in session has no daily cap, uploads stop at about 2 GB a day for the whole site, and you can change both limits in Settings. Details: [guides/site.md](guides/site.md#settings) and issue [#197](https://github.com/joiha-steven/plumblog/issues/197).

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

Everything runs in one Worker on your account. The `blog` command on your computer only deploys and backs up.

<picture><source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset=".github/readme/runtime-narrow-dark.svg"><source media="(max-width: 600px)" srcset=".github/readme/runtime-narrow-light.svg"><source media="(prefers-color-scheme: dark)" srcset=".github/readme/runtime-dark.svg"><img src=".github/readme/runtime-light.svg" alt="How plumblog runs. Readers, the admin and an AI agent talk to one Worker on your Cloudflare account. The Worker keeps posts in D1, images in R2 and visit events in Analytics Engine. The blog command on your computer deploys and backs up through the Cloudflare API." width="100%"></picture>

The code is a stack of small Rust crates. Only `worker` talks to the network and the database, so the rest can be tested without Cloudflare.

<picture><source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset=".github/readme/code-map-narrow-dark.svg"><source media="(max-width: 600px)" srcset=".github/readme/code-map-narrow-light.svg"><source media="(prefers-color-scheme: dark)" srcset=".github/readme/code-map-dark.svg"><img src=".github/readme/code-map-light.svg" alt="How the code is laid out. Ten Rust crates, each using only the ones below it, with worker as the only crate that does I/O. Beside them: the admin in web/admin, the spring theme, plugins, locales, migrations and guides for AI agents." width="100%"></picture>

## Links

- `blog guide` lists every guide (setup, writing, themes, plugins, backup, import, export, connecting an AI over MCP). `blog --help` lists every command.
- [CHANGELOG.md](CHANGELOG.md) says what changed in each release.
- To work on plumblog itself, start with [AGENTS.md](AGENTS.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). The one check is `scripts/check` (it also needs `jq`).
- Bugs and ideas: [issues](https://github.com/joiha-steven/plumblog/issues).

## License

The plumblog source code is AGPL-3.0-only. Themes are not covered: the bundled `spring` theme is MIT (`themes/spring/assets/license.txt`), and your own themes, plugins and posts are yours. Details: `NOTICE`.
