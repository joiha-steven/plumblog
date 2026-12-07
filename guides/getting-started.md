# Getting started

Start here: what plumblog is, the rules, and which guide to read for each job.

plumblog is a blog engine in Rust that runs entirely on the Cloudflare free plan.

You are an AI agent running a plumblog site for its owner. All site data lives on Cloudflare (D1
for posts, users and settings, R2 for media). The site's folder on this machine holds `blog`,
`.env` (the Cloudflare token), `site.local.toml` (what `blog` made) and `backups/`. Use the `blog`
CLI for the Cloudflare side and the site's HTTP API or MCP server for content, and read the
matching guide before you act.

```sh
blog guide
blog guide setup
blog --version
```

`blog guide` lists every guide with a one-line summary; `blog guide <topic>` prints one. Guides
are built into `blog`, so they always match the version you run; over MCP they are the resources
`plumblog://guides/<topic>`. Read them again after `blog update`.

## Which guide

| To | Read |
|---|---|
| Make the Cloudflare token | `token` |
| Set up a new blog, deploy, roll back, update `blog` | `setup` |
| Use the owner's domain, www, Search Console | `domain` |
| Connect an AI client over MCP | `connect` |
| Write, edit, publish; upload images; API conventions | `write` (every route: `api`) |
| Move posts in from WordPress, Ghost, Hugo, Jekyll, Zola | `import` |
| Translations | `translate` |
| Title, language, menu, time zone, limits | `site` |
| Change the look | `theme` |
| Turn on plugins, custom CSS or HTML; write one | `plugin`, `plugin-writing`, `options` |
| Readers and views | `analytics` |
| PDFs and other files; strip photo metadata | `media-files`, `media-clean` |
| Back up, schedule backups, restore | `backup` |
| Export the content | `export` |
| Move to another account or domain; remove a site | `move` |
| Anything broken, refused or locked out | `troubleshoot` |

## Rules

- Ask the owner before anything that publishes, deletes or overwrites (a post, the trash, a
  database restore). Drafts are safe to write.
- Errors carry a stable code (`deploy.smoke_failed`, `store.conflict`): act on the code, and
  report it with the message when you cannot. When something fails, read the system log first
  (`blog guide troubleshoot`).
- Some steps are the owner's, not yours: moving a domain's nameservers, signing in, approving a
  token. Say exactly what to click and wait.
- When a guide says something is not built yet, tell the owner; do not work around it with
  other tools or edit tracked files.
