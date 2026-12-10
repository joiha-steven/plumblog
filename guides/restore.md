# Restore

Put the database and media back from a Time Travel bookmark or a `blog backup` copy.

Run in the site's folder (`blog guide setup`); backups are made as in `blog guide backup`.

To a Time Travel bookmark (within 7 days, 30 on Workers Paid) or from a `.sql` file of any age, then the media:

```sh
blog rollback --db <bookmark> --yes
blog restore backups/<utc>-<database>.sql --yes
blog restore --media --yes
```

The first two overwrite the whole database and cancel running queries; ask the owner first,
and keep the undo command they print. Without `--yes`, `blog restore` only checks and prints
its plan. It refuses a file that is not a blog backup, another site's (`--allow-other-site`),
one from newer code (`restore.backup_newer`: update `blog` first) or a cut one (no row
counts). It saves a bookmark, imports (ids used since the backup are never handed out again),
reruns missing migrations and moves the cache version past every value used before. Fewer
rows than the file in a table the site never prunes is `restore.count_mismatch`; if that or a
migration fails, give the owner the undo command it prints (deploy names the same one). Last, it
signs everyone out and revokes every token, invite and code; if that fails or a run dies, run `blog
restore --reset-credentials --yes`. The owner signs in again, makes new tokens, redoes password,
passkey and user changes since the backup, and checks webhooks. Any commenter the owner trusted
since the backup is new again (approve their next comment); any commenter browser the owner blocked
since then is unblocked (block it again). Passwords and passkeys are as they were then, passkey
counters too: sign in once with each passkey, and remove any the owner does not recognise.
`blog restore --media` (after the database) puts back each file the database lists and R2 lacks,
from `backups/media` (`--from <dir>`) when `manifest.json` vouches for it, never overwriting; a file over 300 MiB (the API's limit for
one upload) goes up in parts through R2's S3 API, same token. Installed themes come back from
`backups/packages` too; one missing from both only warns, and the site shows its bundled theme.
Re-runs fix Cloudflare errors; other failures need the owner (see the error). The OS frees
`.blog-deploy.lock` even for a killed run: never delete it (network drive: `blog guide setup`).

A restore also revokes your own API token: once the owner has signed in again, make a new one
with `blog token create` (`blog guide write`) before you call the API.
