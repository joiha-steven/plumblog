# plumblog

![status: alpha](https://img.shields.io/badge/status-alpha-orange) ![license: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue)

I have run several WordPress blogs for more than ten years. Over that time I spent more evenings on servers than on writing: hosting to pay for and patch, a plugin update that broke the theme, a PHP update that broke the plugin, and the quiet worry that tonight is the night someone gets in. I got tired of it, so I built plumblog.

plumblog is a blog that runs on your own Cloudflare account, on the free plan, with no server for you to look after.

**If you want an AI to run it**, it can do the whole job: deploy the site, write and publish posts, make themes and plugins. It works through an MCP server, the `blog` command and the HTTP API, and the [guides](guides/) are written for it to read.

**If you want to stay anonymous**, an anonymity mode is being built and comes in 0.1.x. Two things are always on already: location data (GPS) is removed from every image you upload, and the sign-in limiter stores keyed hashes (HMAC) instead of your visitors' IP addresses.

**If you want to own your data**, it all sits in your own account. `blog backup` copies the database and the images to your computer, the export guide turns every post into a plain Markdown file, and the code is AGPL-3.0, so it stays open.

**Live demo:** https://demo-plumblog.stevensdesk.com (Vietnamese and English posts)

<img src="docs/images/reader-post.webp" alt="A post on the demo site" width="49%"> <img src="docs/images/admin-posts.webp" alt="The admin post list, with sample data" width="49%">

This is an alpha. The demo runs on it, but expect rough edges, and keep backups.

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

On the free plan one user can write about 25,000 database rows a day (one post save is about 40) and upload about 2 GB. That is plenty for a personal blog and slow for a big import. Details: [guides/site.md](guides/site.md#settings) and issue [#197](https://github.com/joiha-steven/plumblog/issues/197).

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

Run every `blog` command in this folder. Your site records and backups stay here and are ignored by git, and your posts never live in the repo. To update: `git pull`, `cargo install --path crates/cli --locked`, `blog deploy --build`. Every deploy backs up first.

## Coming from WordPress?

There is no import button yet. Give your AI the import guide (`blog guide import`): it reads the WordPress export file, uploads the images, turns the HTML into Markdown, keeps your slugs and adds redirects for old links. plumblog has tags and no categories, so your categories become tags. Ghost, Hugo, Jekyll and Zola work the same way.

## Links

- `blog guide` lists every guide (setup, writing, themes, plugins, backup, import, export, connecting an AI over MCP). `blog --help` lists every command.
- [CHANGELOG.md](CHANGELOG.md) says what changed in each release.
- To work on plumblog itself, start with [AGENTS.md](AGENTS.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). The one check is `scripts/check` (it also needs `jq`).
- Bugs and ideas: [issues](https://github.com/joiha-steven/plumblog/issues).

## License

The plumblog source code is AGPL-3.0-only. Themes are not covered: the bundled `spring` theme is MIT (`themes/spring/assets/license.txt`), and your own themes, plugins and posts are yours. Details: `NOTICE`.
