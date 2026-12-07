# Backup

Keep the blog's data safe: what Cloudflare keeps for you, what to copy off it, and how to restore.

All data lives in D1 (posts, users, settings, log) and R2 (media). Code lives in git and is
never backed up. Run commands in the site's folder; see `blog guide setup` for the token.

## What already exists

- **Time Travel**: D1 can return to any minute of the last 7 days (free plan). Every
  `blog deploy` and `blog backup` records a bookmark in `site.local.toml`.
- **SQL dumps**: `blog` reads the database page by page and writes
  `backups/<utc>-<database>.sql` itself (mode 0600, ignored by git); Cloudflare's own export
  refuses a database with a search index, which every blog has. The site stays up, but every
  row read counts against D1's daily read limit (5 million on the free plan). The copy is not
  one instant: its first lines name the bookmark taken just before, its last lines the rows
  per table. `blog deploy` writes one when migrations are pending, or always with `--export`.
- **`blog backup`**: a dump without deploying, plus every media file (pictures with their resized
  variants, and any PDF, Office file, ZIP, text file or video) from R2 to `backups/media/<r2 key>`, and installed themes (R2 `packages/`) to `backups/packages/`. Long rows go in pieces under D1's limit of
  100,000 bytes per statement; a row added during the copy brings the rows it points to.

```sh
blog backup
```

`--no-media` copies only the database (no media, no installed themes); `--out <dir>` picks another folder than `backups/`.
Media is fetched up to 6 files at a time and copying resumes: `backups/media/manifest.json` lists each file's size and SHA-256, and a
re-run fetches only what is missing or changed. Each file is checked against the size the
database records, and against R2's checksum when it is a plain MD5. A file that fails is not
saved; the run goes on and ends with exit code 1 (`backup.incomplete`) and a list: run it
again to retry. A file not in R2 (`backup.object_missing`) also ends with exit code 1; if all
are missing, suspect the token's R2 permission (`blog guide token`) or the bucket first.

Each run records itself as the site's `last_backup` setting (`at`, `database`, `media`
counts or null, `complete`) and in `site.local.toml`; only `blog backup` writes it.

Copy `backups/` off this machine and keep it private: it holds password hashes and drafts.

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
from `backups/media` (`--from <dir>`) when `manifest.json` vouches for it, never overwriting; a file over 300 MiB (the API's limit for one upload) goes up in parts through R2's S3 API, same token. Then installed themes from `backups/packages`, the same way; a theme file missing from both is a warning, and the site shows its bundled theme until that theme is installed again.
Re-runs fix Cloudflare errors; other failures need the owner (see the error). The OS frees
`.blog-deploy.lock` even for a killed run: never delete it (network drive: `blog guide setup`).
