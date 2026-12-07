# Backup

Keep the blog's data safe: what Cloudflare keeps for you, what to copy off it, and how to restore.

All data lives in D1 (posts, users, settings, log) and R2 (media). Code comes with each
release and is never backed up. Run commands in the site's folder; see `blog guide setup` for the token.

## What already exists

- **Time Travel**: D1 can return to any minute of the last 7 days (free plan). Every
  `blog deploy` and `blog backup` records a bookmark in `site.local.toml`.
- **SQL dumps**: `blog` reads the database page by page into `backups/<utc>-<database>.sql` (mode 0600, ignored by git); Cloudflare's own export
  refuses a database with a search index, which every blog has. The site stays up, but each row read counts against D1's daily limit
  (5 million, free plan). It opens with the bookmark taken just before, ends with rows per table. `blog deploy` writes one when migrations are pending, or with `--export`.
- **`blog backup`**: a dump without deploying, plus every media file (pictures with their sizes,
  PDF, Office, ZIP, text, video) from R2 to `backups/media/<r2 key>`. Long rows go in pieces under
  D1's 100,000-byte statement limit; a row added during the copy brings the rows it points to.

`blog backup --no-media` copies only the database; `--out <dir>` picks another folder. Media comes 6 files at
a time and resumes: `backups/media/manifest.json` has each file's size and SHA-256, so a re-run
fetches only what is missing or changed. A file that fails the size the database records, or R2's checksum, is not saved; the
run goes on and exits 1 (`backup.incomplete`) with a list: run it again. A file not in R2
(`backup.object_missing`) also exits 1; if all are missing, check the token's R2 permission
(`blog guide token`) or the bucket. Each run records itself as the site's `last_backup` setting
(`at`, `database`, `media` counts or null, `complete`) and in `site.local.toml`; only `blog backup` writes it.

Copy `backups/` off this machine and keep it private: it holds password hashes and drafts. Moving to another account or domain starts with a backup: `blog guide move`.

## Schedule it

Weekly suits most blogs; Time Travel covers the days between. Linux, or a Mac that stays awake:
`crontab -e` as the owner's user, add the line below (Sundays 03:00), use the folder's absolute path.
A Mac that sleeps skips cron runs: use a launchd agent instead, `~/Library/LaunchAgents/plumblog.backup.plist` with `Label`, `ProgramArguments` `/bin/sh`, `-c` and the same command, and `StartCalendarInterval` `Weekday` 0, `Hour` 3; load it once with `launchctl bootstrap gui/$(id -u) <that file>`. launchd runs a missed job on wake. Exit code 1 means an incomplete copy: read the log, run it again.

```sh
0 3 * * 0 cd /path/to/site && ./blog backup >> backups/cron.log 2>&1
```

## Restore

To a Time Travel bookmark (within 7 days) or from a `.sql` file of any age, then the media:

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
migration fails, give the owner the undo command it prints (deploy names the same one). Last, it signs everyone out and revokes every token, invite and code; if that fails or a run dies, run `blog restore --reset-credentials --yes`. The owner signs in again, makes new tokens, redoes password, passkey and user changes since the backup, and checks webhooks. Passwords and passkeys are as they were then, passkey counters too: sign in once with each passkey, and remove any the owner does not recognise.
`blog restore --media` (after the database) puts back each file the database lists and R2 lacks,
from `backups/media` (`--from <dir>`) when `manifest.json` vouches for it, never overwriting.
Re-runs fix Cloudflare errors; other failures need the owner (see the error). The OS frees
`.blog-deploy.lock` even for a killed run: never delete it (network drive: `blog guide setup`).
