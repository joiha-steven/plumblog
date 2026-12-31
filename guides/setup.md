# Setup
Put a blog on Cloudflare, deploy new versions, roll back, and create the first owner. Run these in
the site's folder (built from source: the plumblog checkout). `blog` reads the token and account id
from the environment or `.env`; it keeps what it made in `site.local.toml`.

```sh
blog guide token
blog setup --check-token
blog setup
blog deploy
```

1. `blog guide token` says how to create the token; `--check-token` checks it.
2. `blog setup` makes the database, media bucket, Worker, secrets, Turnstile and a one-time
   setup code for the owner. Safe to run again. `--domain <host>` and `--alias <host>` serve the blog on the owner's
   domain: read `blog guide domain` first (zone on Cloudflare; a zone Redirect Rule between the hosts can loop). `--region`
   (`auto`, `asia`, `oceania`, `europe-west`, `europe-east`, `america-east`, `america-west`) places a new database and
   bucket; ask the owner where readers are. Unset: a terminal is asked, a script gets `auto`. Never movable: new site + restore.
3. `blog deploy` fetches its release bundle once, checked against a hash built into `blog`; a
   build from source needs `--build` (builds in the plumblog checkout) or `--bundle <dir>`.
   Order: token; a Time Travel bookmark and, if migrations are pending or with `--export`, a SQL
   dump in `backups/` (query API: the site stays up, reads count against D1's daily limit);
   migrations; static files; new Worker version; switch; cron; check `/healthz` and `/` for up
   to 60 s, else the previous version returns (`deploy.smoke_failed`). Anonymity mode on: Logs and
   Logpush off, workers.dev too once the domain serves (failed: `deploy.anonymity_incomplete`, rerun). Steps: `deploys` in `site.local.toml`; keep `.blog-deploy.lock` (the OS frees it; network drive: one machine).
   Then, with an owner token in `PLUMBLOG_TOKEN`, it redeploys `<name>-jobs` (plugins' server parts); unfinished, or no token while one is on: exit 1 (`deploy.plugins_incomplete`), rerun.
4. Give the owner the site address and the setup code; they open `<origin>/admin/setup` and create their
   account. The code works once, for 24 hours; `blog setup` again prints a new one while no owner exists. Never store or log it.
   No browser: `blog setup owner --login <login> --password-stdin` (without the flag: a hidden prompt). 12+ characters, never an argument; only while no user exists.
5. Made with the Deploy to Cloudflare button? `blog setup --adopt <worker>`, not plain `blog setup` (it could make a second, empty blog). Ask the owner for the name (dashboard, Workers & Pages) and to confirm what it
   prints: without a terminal the flag is the yes. Then `blog deploy`; the owner disconnects the GitHub repo (Worker > Settings > Builds).

`--no-turnstile --yes-i-understand` turns Turnstile off (only when the owner asks: a flood of wrong
sign-ins can then lock sign-in for everyone, and comments stay off); a run without it turns it on.
`--rotate-limit-key` moves the sign-in limiter to a new key (counts carry over for 20 minutes): use
it when someone else may have seen the database. Removing a site: `blog guide move`.

```sh
blog rollback
blog rollback --to <version-id>
blog rollback --db <bookmark> --yes
```

`blog rollback` returns to the version before the last deploy; `--to` picks a recent one. A version whose bundle
lacked migrations the database has run, or that `blog` did not deploy from this folder, is refused (`rollback.older`)
unless `--allow-older` is added; one that used another database or bucket needs `--to`; one with older Worker secrets
needs `--allow-old-keys` (then check the keys it names). `--db` overwrites the whole database with its state at the bookmark and cancels
running queries, so it needs `--yes`; it prints the bookmark that undoes it. After a failed migration every deploy refuses until
`blog rollback --db` to that migration's own bookmark (printed with the failure) has run; another also needs
`--clear-failed-migration`. `cf.network_write_uncertain`: the change may already be applied; look before you retry.

## Updating

From a release (the `blog` file, no git): `blog update --check`, `blog update`, then `blog deploy`. `blog update`
installs a release only if its signed `SHA256SUMS` checks out; `--to vX.Y.Z` picks one, an older one is refused unless
you add `--allow-older`. A `release.*` or `update.*` error about a hash or signature means a download was not the
official file: follow the message, never work around it. Guides ship inside `blog`: read them again after. Built from
source: `git pull`, `cargo install --path crates/cli --locked`, `blog deploy --build`; never edit tracked files. Release
notes say the renderer changed? After the deploy run `blog posts rerender` (`--dry-run` first), or saved posts keep the
old look; deploy and restore print this line themselves when a sample of posts would change. A run stops at half the day's D1 writes; rerun it the next day.
