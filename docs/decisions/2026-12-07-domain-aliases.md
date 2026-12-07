# 2026-12-07 Custom domain aliases and one address per site

A WordPress site lives at `example.com` and `www.example.com`; `blog setup --domain` attached one
of them, so the other went dead on the day of the move. `blog setup --domain <host> --alias <host>`
(repeatable) now attaches every host as a Workers Custom Domain. The domain is the site's origin;
each alias's zone is looked up with the domain's before anything changes. Aliases are kept in
`site.local.toml` and attached again on every run (idempotent); setup never detaches one.

One address per site, for search engines and for cookies (the admin session is per host): the JS
entry answers GET and HEAD on any host other than the origin with a 301 to the same path and query
there. Inputs are two plain-text bindings `blog deploy` sets, so the rule costs no D1 read and runs
before the wasm loads: `PLUMBLOG_ORIGIN_HOST` (the domain; aliases redirect from the first deploy)
and `PLUMBLOG_DEV_NAME` (the Worker name; only once the domain has served a version, since until
then workers.dev is the smoke target). Only `<name>.<sub>.workers.dev` redirects: version previews
and local hosts never do. `/healthz` and `/_theme/` stay (deploy reads them from workers.dev), and
so do `/api/` and `/mcp` and every other method (a 301 turns a POST into a GET). The 301 says
`max-age=86400` so a browser can learn a later move. `blog setup --keep-workers-dev` stops the
workers.dev redirect from the next deploy, for drills and for owners who want both.

Not done: moving DNS. A domain whose DNS is elsewhere, or in another Cloudflare account, is refused
with a plain message to move it to the token's account first; an existing DNS record on a host is
never overwritten for the owner.

Found in the drill: a zone's own redirect rule (Cloudflare's "Redirect from WWW to root" template)
answers `www.*` before the Worker, so with `--domain example.com --alias www.example.com` the www
301 may come from the zone, which is harmless. With `--domain www.example.com` and such a rule the
two redirects loop: the owner must remove the zone rule or make the apex the domain.
