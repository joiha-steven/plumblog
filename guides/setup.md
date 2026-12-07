# Setup

Put a blog on Cloudflare, deploy new versions, roll back, and create the first owner. Run these in
the site's folder (built from source: the plumblog checkout). `blog` reads the token and account id
from the environment or `.env`; it keeps what it made in `site.local.toml`.

```sh
blog guide token
blog setup --check-token
blog setup
blog deploy
blog deploy --build
blog deploy --bundle <dir>
```

1. `blog guide token` says how to create the token; `--check-token` checks it.
2. `blog setup` makes the database, media bucket, Worker, secrets, Turnstile and a one-time
   setup code for the owner. Safe to run again. `--domain <host>` adds a custom domain. `--region`
   (`auto`, `asia`, `oceania`, `europe-west`, `europe-east`, `america-east`, `america-west`) places a new database and
   bucket; ask the owner where readers are. Unset: a terminal is asked, a script gets `auto`. Never movable: new site + restore.
3. `blog deploy` fetches its release bundle once, checked against a hash built into `blog`; a
   build from source needs `--build` (builds in the plumblog checkout) or `--bundle <dir>`.
   Order: token; a Time Travel bookmark and, if migrations are pending or with `--export`, a SQL
   dump in `backups/` (query API: the site stays up, reads count against D1's daily limit);
   migrations; static files; new Worker version; switch; cron; check `/healthz` and `/` for up
   to 60 s, else the previous version returns (`deploy.smoke_failed`). Anonymity mode on: Logs and
   Logpush off, workers.dev too once the domain serves (failed: `deploy.anonymity_incomplete`, rerun).
   Steps: `deploys` in `site.local.toml`. Keep `.blog-deploy.lock` (the OS frees it; network drive: one machine).
4. Give the owner the site address and the setup code; they open `<origin>/admin/setup` and create their
   account. The code works once, for 24 hours; `blog setup` again prints a new one while no owner exists. Never store or log it.

```sh
blog rollback
blog rollback --to <version-id>
blog rollback --db <bookmark> --yes
```

`blog rollback` returns to the version before the last deploy; `--to` picks a recent one. A
version whose bundle lacked migrations the database has run, or that `blog` did not deploy from
this folder, is refused (`rollback.older`) unless `--allow-older` is added. `--db` overwrites
the whole database with its state at the bookmark and cancels running queries, so it needs
`--yes`; it prints the bookmark that undoes it. After a failed migration every deploy refuses
until `blog rollback --db` to that migration's own bookmark (printed with the failure) has run;
another bookmark also needs `--clear-failed-migration`. `cf.network_write_uncertain` means the
change may already be applied: look before you retry.

## Updating

Run `blog update` (`--check` only asks), then `git pull` for the guides, then `blog deploy`
(built from source: `git pull`, `cargo install --path crates/cli --locked`, `blog deploy --build`).
It installs a release only if its signed `SHA256SUMS` checks out; `--to vX.Y.Z` picks one; an
older one is refused unless you add `--allow-older`. A `release.*` or `update.*` error about a
hash or signature means a download was not the official file: follow the message, never work
around it. Never edit tracked files for one site: a pull must not conflict. Admin Settings > Update: `update.rollback_first` (or Cloudflare error 10215 saving the token) means a failed or rolled back update holds its canary: roll back if offered, then dismiss. `health_timeout`: the new version didn't answer within 3 minutes, so the old one is back; database changes stay (the restore point undoes them); try later.

## Lost owner access

`blog admin reset [--login <owner>] --yes` ends that owner's sessions, passkeys, password, API tokens (`--keep-tokens` keeps them) and unused invites, makes every browser that signed in before count again for the site-wide sign-in limit, and prints a 1-hour code for `<origin>/admin/reset`.
No `--yes`: plan only. Both list the other active owners: disable any you do not know. After: re-add passkeys, rotate webhook secrets and any other secret the admin shows, review users and invites.
`admin.reset_unmarked`: `blog setup`, `blog deploy`, retry; `admin.reset_foreign`: `blog setup`, retry; `auth.reset_expired` on the page: run it again.
