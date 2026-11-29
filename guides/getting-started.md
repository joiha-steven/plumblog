# Getting started

plumblog is a blog engine in Rust that runs entirely on the Cloudflare free plan.

You are an AI agent operating a plumblog site. Code lives in git; all site data lives on
Cloudflare (D1 for content, R2 for media). Use the `blog` CLI and the site's HTTP API, and
read the matching guide before you act.

```sh
blog guide
blog --version
```

`blog guide` lists every guide with a one-line summary; `blog guide <topic>` prints one. Start
with `setup` for a new site and `write` for the API conventions every other guide uses.
Guides are embedded in the binary, so they always match the version you are running.

## Rules

- Ask the owner before anything that publishes, deletes or overwrites (a post, the trash, a
  database restore). Drafts are safe to write.
- Errors carry a stable code (`deploy.smoke_failed`, `store.conflict`): act on the code, and
  report it with the message when you cannot.
- When a guide says something is not built yet, tell the owner; do not work around it with
  other tools or edit tracked files.
