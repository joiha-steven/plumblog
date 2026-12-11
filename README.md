# plumblog

**A whole blog on Cloudflare's free plan. No server to run.**

[![release](https://img.shields.io/github/v/release/joiha-steven/plumblog)](https://github.com/joiha-steven/plumblog/releases/latest) ![status: alpha](https://img.shields.io/badge/status-alpha-orange) ![license: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue)

I've run WordPress blogs for more than ten years, several at a time, and somewhere along the way I started spending more evenings on servers than on writing. A plugin update would break the theme, then a PHP update would break the plugin. I never stopped worrying that someone would get in. So I built plumblog.

<picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/hero-dark.webp"><img src=".github/readme/hero-light.webp" alt="The demo blog, Marrow &amp; Quill: its front page in a desktop browser, with posts in English and Chinese and language labels, and a post on a phone." width="100%"></picture>

plumblog runs your whole blog on Cloudflare, in your own account. There's no other server. *(0.1.2)* Once a day it checks for updates: it asks the plumblog update server which release is newest (or GitHub, if that server fails or takes over 5 seconds), and asks each installed theme's and plugin's own update address. [What your blog sends out](docs/privacy.md) lists every call. v0.1.1 makes none of these daily checks.

- **$0 to run.** It fits Cloudflare's free plan, and one command, `blog setup`, creates every piece.
- **Fast by default.** Lighthouse gives the demo 100 on desktop and 99 to 100 on mobile, with no layout shift.
- **Let an AI run it.** It can deploy, write, publish, and build themes and plugins, over MCP, the `blog` command or the API.
- **Stay anonymous.** One switch: no sign-in history, a 7-day log, day-only UTC dates, and pictures stripped of metadata and renamed. PDF, Office, video and archive uploads are refused while it's on, since they can carry your name or place. *(0.1.2)* The daily check for a newer plumblog release is not covered by the switch (the daily theme check is turned off by it).
- **Keep your data.** It sits in your own account. `blog backup` copies it to your computer, posts export as Markdown, and the code is AGPL-3.0.

**[Install](#install)** takes about half an hour the first time, most of it making one Cloudflare token. [The step-by-step guide](docs/install.md) walks through it.

> **Which version?** The download is **v0.1.1**. This page describes `main`, which is ahead of it. Things that arrive in the next release, **0.1.2**, carry a *(0.1.2)* tag, and 0.1.2 is not out yet. If you installed v0.1.1, those parts aren't there.

**Website:** https://plumblog.stevensdesk.com. **Live demo:** https://demo-plumblog.stevensdesk.com, a made-up workshop blog in English with some posts in Japanese, Vietnamese, Portuguese and Chinese. plumblog is still an alpha, so expect rough edges and keep backups.

## All on Cloudflare

- **Workers** serve every page, the admin and the API from the Cloudflare data center closest to each reader.
- **D1**, Cloudflare's database, holds your posts, settings and accounts. **R2** holds your images and pages rendered ahead of time.
- **Cron Triggers** wake the blog every 10 minutes to publish scheduled posts and send webhooks. **Turnstile** stops bots on comments, and on sign-in after a few wrong passwords.
- **Your own domain** gets free HTTPS if its DNS is on Cloudflare. Without one, you get a `workers.dev` address.

You don't rent a machine or patch PHP and an operating system, and nobody backs up a database box by hand. The free plan allows 100,000 Worker requests a day (every page view and every image counts), 5 GB of database and 10 GB of images. If you outgrow it, Workers Paid starts at $5 a month; pick Paid in Settings and plumblog raises its own caps to match (400,000 rows a day per token, 20 GB of uploads). plumblog keeps your writes inside the plan's daily limit: API tokens and other writers can save about 25,000 database rows a day (one post save is about 40), so a big import takes a few days. Your own signed-in session has no daily cap, uploads stop at about 2 GB a day for the whole site, and you can change both caps in Settings. Details: [guides/site.md](guides/site.md#settings) and issue [#197](https://github.com/joiha-steven/plumblog/issues/197).

<picture><source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset=".github/readme/runtime-narrow-dark.svg"><source media="(max-width: 600px)" srcset=".github/readme/runtime-narrow-light.svg"><source media="(prefers-color-scheme: dark)" srcset=".github/readme/runtime-dark.svg"><img src=".github/readme/runtime-light.svg" alt="How plumblog runs. Readers, the admin and an AI agent talk to one Worker on your Cloudflare account. The Worker keeps posts in D1, images in R2 and visit events in Analytics Engine. The blog command on your computer deploys and backs up through the Cloudflare API." width="100%"></picture>

- Lighthouse 12.8 on five demo pages (median of three runs each, December 9, 2026): performance 100 on desktop and 99 to 100 on mobile. Accessibility, best practices and SEO are 100, and layout shift (CLS) is 0 on every page. Home, the feed and the newest posts are rendered ahead of time into R2, and other pages are cached after their first view. A stored page takes about 2 ms to serve. Rendering one takes 40 to 130 ms.
- A page is 93 to 138 KB over the wire, fonts and images included. The HTML is 15 to 20 KB, and the JavaScript is 18 KB in four small files, with no framework. Images are resized in your browser when you upload them, to AVIF with WebP as a fallback, from 480 to 2400 px wide. Pages get `srcset`, width and height, and lazy loading. The fonts are served from your own site and split by alphabet, so a page downloads only the letters it uses (Inter and JetBrains Mono in the default style; Book and Magazine load their own serif fonts, and only on a blog that picked them).

## Build on it

- **HTTP API** under `/api/v1/`, with scoped tokens. `blog guide api` prints every route, generated from the code. **MCP server** at `<your site>/mcp`, so an AI client can read and write the blog: [guides/connect.md](guides/connect.md).
- **`blog` command** for setup, deploys, backups, restores, updates, themes, plugins, tokens and stats. `blog --help` lists it all.
- **Themes** are folders of [MiniJinja](https://github.com/mitsuhiko/minijinja) templates (Jinja syntax), CSS and locale files. `blog theme dev` previews one with sample posts, and `blog theme pack` turns it into one zip: [guides/theme.md](guides/theme.md). One theme, `spring`, comes bundled, and *(0.1.2)* it has three styles (see Made for reading). *(0.1.2)* `blog theme install theme.zip`, or Appearance in the admin, puts a theme live in seconds with no deploy, goes back in a click, and falls back to `spring` if it fails to load. A daily check tells you when an installed theme has an update, and Appearance installs it in one click: the zip has to match what the author published and carry the same signature as the version you have. Old versions you no longer use have a Remove button.
- **Plugins** add HTML to theme slots, plus CSS and JavaScript that run in the reader's browser, never on the server. `blog plugin pack` makes a zip, and *(0.1.2)* the owner installs it with no deploy (Settings > Plugins, or `blog plugin install`), seeing the outside hosts it says it talks to (a declaration, not a guard) and who signed it. Settings > Plugins installs an update in one click, and asks you first when the update wants to talk to sites the version you have doesn't: [guides/plugin-writing.md](guides/plugin-writing.md), [guides/plugin-install.md](guides/plugin-install.md). The sample plugins in `plugins/` are AGPL-3.0 like the core. There's no place to browse themes and plugins yet, so you find a zip yourself.
- **Webhooks** tell your own service when a post is published, updated or deleted, or when comments are waiting for your review (one summary at most every 10 minutes), signed with HMAC-SHA256: [guides/plugin.md](guides/plugin.md), [guides/comments.md](guides/comments.md).

<picture><source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset=".github/readme/code-map-narrow-dark.svg"><source media="(max-width: 600px)" srcset=".github/readme/code-map-narrow-light.svg"><source media="(prefers-color-scheme: dark)" srcset=".github/readme/code-map-dark.svg"><img src=".github/readme/code-map-light.svg" alt="How the code is laid out. Ten Rust crates, each using only the ones below it, with worker as the only crate that does I/O. Beside them: the admin in web/admin, the spring theme, plugins, locales, migrations and guides for AI agents." width="100%"></picture>

## What works today

Items tagged *(0.1.2)* are on `main` and not in the v0.1.1 download yet.

### If you write

- Write in the browser in Markdown, with drafts, scheduled posts, tags and series. Drag in images: they're resized and stripped of location in your browser.
- Attach PDFs, Office files, ZIPs, text, and MP4 or WebM video that plays in the post. In v0.1.1 a file can be up to 20 MB. *(0.1.2)* Files up to 500 MB go up in pieces, and a dropped connection picks up where it left off. A photo over 20 MB is attached as a download instead of shown. On the free plan, Cloudflare can cut off an attached file between 8 and 20 MB. Photos you add in the editor are fine.
- Post in several languages, linked to each other for search engines. Word counts and excerpts count Chinese and Japanese by character.
- The admin, the `blog` command and the theme speak English and Vietnamese. *(0.1.2)* Spanish, Japanese, Korean and Chinese (Simplified and Traditional) come with it.
- On a phone, add the admin to your Home Screen and see waiting comments as a number on its icon.
- *(0.1.2)* Comments work in place: Reply opens under the comment, a Preview button shows how it will look, and for 15 minutes a reader can edit or delete their own waiting comment. Each comment gets a round avatar with the author's first letter, drawn on your own site, so nothing is fetched from anywhere else. In the admin you see whole threads, answer a comment on the spot, and trust or block a browser from the queue. Comments still work without JavaScript. The editor's preview shows the page the way readers get it: Phone, Tablet or Desktop, light or dark, with your theme's scripts running walled off from the admin. You can also mark a few tags as sections, which Spring shows in the menu and above a post's title. Comments waiting for your review can be emailed to you as one digest an hour through Cloudflare Email: off until you switch it on and add the email binding by hand ([guides/comments.md](guides/comments.md)); `blog deploy` does not keep that binding yet.

### If you run the blog

- Sign in with a password or a passkey. Invite other writers. A writer can edit and delete any post, and the owner alone manages settings, people, themes and plugins.
- Search (for a word that more than 1,000 posts of one language use, it looks at the newest 1,000), RSS, Atom and JSON feeds, comments with a spam check (see Install: comments need Turnstile), webhooks, redirects and cookieless stats.
- Backup and restore of the database and images, export as Markdown, and deploys that roll back by themselves if the new version fails.
- Anonymity mode is one switch in Settings, owner only. It turns off sign-in history, keeps a 7-day log and shows UTC dates as a day. Uploaded pictures are stripped of all metadata and renamed. PDF, Office, video and archive uploads are refused while it's on. Files you uploaded before you turned it on stay as they were: `blog media clean` only cleans pictures. Outside anonymity mode, pictures lose their location and other files keep whatever is inside them. `blog deploy` turns off Cloudflare's Workers Logs for you.
- Free or Paid plan switch in Settings, which sets plumblog's own limits. Every setting has a "?" help. Edits show at once. There's no cache to clear: a published post, a new image or a changed setting is what readers get on their next request, and a scheduled post goes out on time. [guides/cache.md](guides/cache.md) is for the day a page looks stale.
- *(0.1.2)* Update from Settings > Update, once you turn on "Allow updates from the admin" there (it's off by default). It installs the newest release, tested first. It's new, and nobody has tried it yet on a blog made with the button. Once a day your blog also asks the plumblog update server which release is newest (or GitHub, if that server fails or takes over 5 seconds), and Cloudflare adds your blog's domain to that request. You can't turn that one off, anonymity mode included. With anonymity off, it also asks each installed theme's own update address once a day. The request itself carries nothing about your blog, but Cloudflare adds the same domain header, so the theme's publisher can see which blog asks. [docs/privacy.md](docs/privacy.md) lists everything your blog sends out.
- *(0.1.2)* Reader pages only run the scripts the page itself prints: your theme's, your plugins', your own custom code and the comment form's Turnstile bot check. A script injected from somewhere else is blocked. If your custom code uses an inline event handler such as `onclick=`, it stops working: use a script instead.
- *(0.1.2)* `blog setup --region` picks where your data lives, `blog setup owner` creates the owner without a browser, `blog posts rerender` brings old posts up to date after an update changes how they look, and `blog setup --alias` adds a `www` address.
- Demo mode, for a public showcase: set the Worker secret `DEMO_MODE` to `1` and the writer named `demo` can read the whole admin but save nothing.

## Made for reading

This is the part your readers see, and a lot of the work went into it. The bundled theme follows each reader's light or dark setting, and a button in the header switches it. Every picture below comes in both. The picture frame, the language labels on posts, and line numbers on code blocks are *(0.1.2)*. The code block's language name, math, highlights and footnotes are in v0.1.1.
<p><picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/read-math-dark.webp"><img src=".github/readme/read-math-light.webp" alt="A post about the width of a book spine in a desktop browser and on a phone, with formulas inside the sentences and on their own lines. Commas, periods and brackets stay beside their formulas." width="100%"></picture></p><p align="center"><b>Math, right in the sentence.</b> Write <code>$x$</code> or <code>$$x$$</code>. It becomes MathML when you save, so readers download no math script, and a comma never drops to the next line without its formula.</p>
<p><picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/read-marks-dark.webp"><img src=".github/readme/read-marks-light.webp" alt="A post in English, Japanese and Chinese with yellow, green and pink highlights, underlines, struck-through words, and a footnote set in the right margin." width="100%"></picture></p><p align="center"><b>Mark up a line the way you would on paper.</b> <code>==highlight==</code> (yellow, green or pink), <code>++underline++</code> and <code>~~strikethrough~~</code>, in Japanese, Chinese and Korean too, with no extra spaces. Footnotes sit in the margin on a wide screen and open in place on a phone.</p>
<p><picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/read-code-dark.webp"><img src=".github/readme/read-code-light.webp" alt="Code blocks in a desktop browser and on a phone: a Rust block with its language name, line numbers and a Copy button, a two-line block with no language and no header bar, and a shell command." width="100%"></picture></p><p align="center"><b>Code people can copy.</b> A block with a language shows its name, and one without gets no header bar. From three lines on there are line numbers, which never end up in the clipboard. Wide code scrolls, or wraps with one tap.</p>
<p><picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/read-languages-dark.webp"><img src=".github/readme/read-languages-light.webp" alt="The front page lists posts with the languages each one comes in, such as EN, JA and VI. On a phone, the Japanese version of a post with highlights and underlines." width="100%"></picture></p><p align="center"><b>One post, several languages.</b> Turn on Multiple languages, add a translation, and readers see which languages a post comes in. Japanese and Chinese text gets taller lines and its own line breaking.</p>
<p><picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/read-frame-dark.webp"><img src=".github/readme/read-frame-light.webp" alt="The admin's Appearance options with Frame pictures switched on, a frame color for light and for dark, and a frame width. On a phone, a post whose picture has that frame." width="100%"></picture></p><p align="center"><b>Frame your pictures, if you like.</b> One switch in Settings &gt; Appearance, with a width and a color for light and for dark. It's off by default, and off adds nothing to your pages.</p>

Underneath, motion and type each live in one place instead of in every theme. Motion: the bundled theme uses the core motion stylesheet, with short timings and a page cross-fade, all off for readers who ask for less motion. Your own theme can ask for it too. *(0.1.2)* Type works the same way. A core typography engine holds the font sets, sizes and line heights; the bundled theme, the editor and the preview all read from it, so what you write looks like what readers see. `blog theme check` warns, with a fix, when a theme sets text under a comfortable floor (body under 16 px, line height outside 1.5 to 1.9, lines over 80 characters). Spring now has three styles in Settings > Look: **Writer** (the default, Inter), **Book** (a printed page on warm paper in Source Serif 4, with a title page, a drop cap and a home that reads as a table of contents) and **Magazine** (a big site name, a lead story beside its picture over a grid of cards, Fraunces headlines). A "Use system fonts" switch turns any style to the reader's own fonts: nothing to download, the sizes stay. Arabic and Hebrew pages lay out right to left in all three. Two limits: Book and Magazine are new and few real blogs have used them, and a browser test compares the editor with the reader for every style (family, size, line height, width), with a short list of display touches the editor doesn't show yet: Book's chapter-title size and italic subheads, and Magazine's pull quotes, subhead font and caption font.

## A look inside

<p><picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/admin-write-dark.webp"><img src=".github/readme/admin-write-light.webp" alt="The plumblog editor in a desktop browser, writing the post Coptic stitch, step by step in Markdown, with a toolbar and an outline of headings. Beside it, the same post in the editor on a phone." width="100%"></picture></p><p align="center"><b>Write in Markdown.</b> A toolbar, an outline of your headings, images you drop in, and a phone layout that keeps up.</p>
<p><picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/admin-posts-dark.webp"><img src=".github/readme/admin-posts-light.webp" alt="The Posts list in a desktop browser, showing drafts, scheduled and published posts with their language, a Filter by tag row on top, and Tags in the sidebar. Beside it, the same list on a phone with a bottom bar." width="100%"></picture></p><p align="center"><b>See every post at a glance.</b> Drafts, scheduled and published, each with its language, and a tag filter one click away.</p>
<p><picture><source media="(prefers-color-scheme: dark)" srcset=".github/readme/admin-settings-dark.webp"><img src=".github/readme/admin-settings-light.webp" alt="The Settings page: the Cloudflare plan choice with a table of what Free and Paid change, and the Anonymity mode switch." width="100%"></picture></p><p align="center"><b>Know your limits.</b> Pick your Cloudflare plan and see what it changes. Anonymity is one switch.</p>

## Install

All you need is a Cloudflare account, and the free plan is enough. There are two ways in.

**With the button,** no terminal needed. *(0.1.2)* **It doesn't work yet.** The button copies a branch named `deploy`, and that branch is only made when a release is cut, so until 0.1.2 is out it points at nothing. Use the `blog` command below for now.

[![Deploy to Cloudflare](https://deploy.workers.cloudflare.com/button)](https://deploy.workers.cloudflare.com/?url=https://github.com/joiha-steven/plumblog/tree/deploy)

1. Click it. Cloudflare copies plumblog into your GitHub account and deploys it to your Cloudflare account, with its database and image storage.
2. It asks for one secret, `SETUP_SECRET`. Make up a long random value, at least 20 characters. A password manager can make one.
3. When it's done, open `<your site>/admin/setup`, type that secret and create your account.

That gets you a working blog, but not comments: the button doesn't set up Turnstile, Cloudflare's bot check, and without it every comment is refused. Turnstile on sign-in, your own domain and analytics need the `blog` command below once too.

**With the `blog` command,** in a terminal. Rust, Node.js and git are only for working on plumblog itself.

1. Download the `blog` file for your computer from the [latest release](https://github.com/joiha-steven/plumblog/releases/latest): macOS, Linux (arm64 or x86_64) or Windows.
2. Unpack it into a new, empty folder and run every `blog` command from there. The folder keeps your site records and backups, and your posts never live in it. On a Mac, a file saved from a browser is blocked until you run `xattr -d com.apple.quarantine blog`. macOS does that to any program Apple hasn't checked, and plumblog's releases aren't sent to Apple. On Windows, type `.\blog.exe` wherever this page says `./blog`.
3. If you want to check the download, save `SHA256SUMS`, its signature `SHA256SUMS.minisig` and [release/minisign.pub](release/minisign.pub) in that folder, [install minisign](https://jedisct1.github.io/minisign/), and run:
   ```sh
   shasum -a 256 -c --ignore-missing SHA256SUMS   # Linux: sha256sum -c --ignore-missing SHA256SUMS
   minisign -Vm SHA256SUMS -p minisign.pub        # signed by the plumblog key?
   ```
4. Run `./blog guide token`. It says which Cloudflare API token to make. Put the token and your account id in a file named `.env`, one per line: `CLOUDFLARE_API_TOKEN=...` and `CLOUDFLARE_ACCOUNT_ID=...`. Then `./blog setup --check-token` tells you if it works.
5. Run `./blog setup`. It makes the database, the image storage and the Worker, and prints your site address and a one-time code. Add `--domain blog.example.com` to use your own domain. *(0.1.2)* It also asks where to keep your data (`--region asia`, for example); that can't be changed later. v0.1.1 has no `--region`, and Cloudflare picks the place.
6. Run `./blog deploy` (`blog` fetches the Worker and the pages from the same release and checks their hash first), then open `<your site>/admin/setup`, enter the code and create your account. *(0.1.2)* For a script or an AI agent, `blog setup owner --login <login>` does that without a browser.

To update, run `./blog update`, which downloads a signed release and checks it before it replaces `blog`, then `./blog deploy`. Every deploy backs up first. *(0.1.2)* When the release notes say posts render differently now, `./blog posts rerender` brings your old posts up to date without touching their edit dates. To change plumblog itself, start with [AGENTS.md](AGENTS.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): the code is small Rust crates, and only `worker` touches the network and the database. Build from source with [Rust](https://rustup.rs), [Node.js](https://nodejs.org) 22 or newer and git: `git clone https://github.com/joiha-steven/plumblog.git && cd plumblog`, then `cargo install --path crates/cli --locked` and `blog deploy --build`. The one check is `scripts/check` (it also needs `jq`).

## Coming from WordPress?

There's no import button yet. Hand your AI the import guide (`blog guide import`). It reads your WordPress export file, uploads the images, turns the HTML into Markdown, keeps your slugs, and adds redirects for the old links. plumblog has tags but no categories, so your categories become tags. Ghost, Hugo, Jekyll and Zola work the same way. [CHANGELOG.md](CHANGELOG.md) says what changed in each release, and bugs and ideas go in [issues](https://github.com/joiha-steven/plumblog/issues).

## License

The plumblog source code is AGPL-3.0-only. Themes are not covered: the bundled `spring` theme is MIT (`themes/spring/assets/license.txt`), and your own themes, plugins and posts are yours. The sample plugins in `plugins/` are AGPL-3.0 like the core. Details: `NOTICE`, and [guides/plugin-writing.md](guides/plugin-writing.md) for plugin authors. This is not legal advice.
