# Restore

Put the database and media back from a Time Travel bookmark or a `blog backup` copy.

Run in the site's folder (`blog guide setup`); backups are made as in `blog guide backup`.

To a Time Travel bookmark (within 7 days, 30 on Workers Paid) or from a `.sql` file of any age, then the media:

```sh
blog rollback --db <bookmark> --yes
blog restore backups/<utc>-<database>.sql --yes
blog restore backups/<utc>-<database>.<fingerprint>.sql.enc --key-file <file> --yes
blog restore --from-site-backup --yes
blog restore --media --yes
```

`--from-site-backup [<run>]` takes the weekly backup plugin's copy from the media bucket: the newest
finished run (one with `manifest.json`), or the run named (`20261206T030000Z`). Every part must
match the manifest's size and SHA-256 and the totals (`restore.site_backup_corrupt`: try an older
run); none finished is `restore.site_backup_missing`. It is saved as `backups/<run>-<database>.sql`,
then restored as a file; an encrypted run (`blog guide backup`) needs `--key-file` and is only
opened in memory, never saved. That dump was read over hours, so rows whose parent was deleted meanwhile
are dropped at its end: fewer rows in those child tables only warn (`cli.restore.counts_reconciled`).

A weekly copy holds the database only: photos and files need `blog backup` and `blog restore --media`. Into a brand-new site the copy is not there: it lives in the old site's bucket
(`<old>-media`), so first copy the run's objects (`manifest.json` and each `part-NNNNN.sql[.enc]`) into the new site's bucket, then restore with the old site's key:

```sh
npx wrangler r2 object get <old>-media/_plumblog/backups/<run>/<file> --file <file> --remote
npx wrangler r2 object put <new>-media/_plumblog/backups/<run>/<file> --file <file> --remote
blog restore --from-site-backup <run> --key-file <key-file> --allow-other-site --yes
```

The new site has no backup key afterwards (restore removes it): run `blog backup key push` again before its weekly copies are encrypted.

The first two overwrite the whole database and cancel running queries; ask the owner first,
and keep the undo command they print. Without `--yes`, `blog restore` only checks and prints
its plan. It refuses a file that is not a blog backup, another site's (`--allow-other-site`; the run then ends by printing `blog setup --change-origin`, which the folder needs before tokens or deploys work again),
one from newer code (`restore.backup_newer`: update `blog` first) or a cut one (no row
counts). It saves a bookmark, imports (ids used since the backup are never handed out again),
reruns missing migrations and moves the cache version past every value used before. Fewer
rows than the file in a table the site never prunes is `restore.count_mismatch`; if that or a
migration fails, give the owner the undo command it prints (deploy names the same one). Last, it
signs everyone out and revokes every token, invite and code; if that fails or a run dies, run `blog
restore --reset-credentials --yes`. The owner signs in again, makes new tokens, redoes password,
passkey and user changes since the backup, and checks webhooks.
Recovery codes are deleted; the run names each user with two-step on (lost phone: `blog admin two-step-off --login <login>`).
Another site's backup turns two-step off for everyone (its codes need that site's key) and names them. Any commenter trusted
since the backup is new again (approve their next comment); any commenter browser the owner blocked
since then is unblocked (block it again). Passwords and passkeys are as they were then, passkey
counters too: sign in once with each passkey, and remove any the owner does not recognise.
`blog restore --media` (after the database) puts back each file the database lists and R2 lacks,
from `backups/media` (`--from <dir>`; `--bundle` and `--build` are accepted and ignored, it runs no migrations) when `manifest.json` vouches for it, never overwriting; a file over 300 MiB (the API's limit for
one upload) goes up in parts through R2's S3 API, same token. Installed themes come back from
`backups/packages` too; one missing from both only warns, and the site shows its bundled theme.
Re-runs fix Cloudflare errors; other failures need the owner (see the error). The OS frees
`.blog-deploy.lock` even for a killed run: never delete it (network drive: `blog guide setup`).

A restore also revokes your own API token: once the owner has signed in again, make a new one
with `blog token create` (`blog guide write`) before you call the API.
