# Backup

Keep the blog's data safe: what Cloudflare keeps for you, what to copy off it, and when.

All data lives in D1 (posts, users, settings, log) and R2 (media). Code comes with each
release and is never backed up. Run commands in the site's folder (`blog guide setup`).

## What already exists

- **Time Travel**: D1 can return to any minute of the last 7 days (free plan). Every
  `blog deploy` and `blog backup` records a bookmark in `site.local.toml`.
- **SQL dumps**: `blog` reads the database page by page into `backups/<utc>-<database>.sql`
  (mode 0600, ignored by git); Cloudflare's own export refuses a database with a search index,
  which every blog has. The site stays up, but each row read counts against D1's daily limit
  (5 million, free plan). The file opens with the bookmark taken just before and ends with the
  rows per table. `blog deploy` writes one when migrations are pending, or with `--export`.
- **`blog backup`**: a dump without deploying, plus every media file (pictures with their sizes,
  PDF, Office, ZIP, text, video) from R2 to `backups/media/<r2 key>`, installed themes to `backups/packages/`. Long rows go in pieces under
  D1's 100,000-byte statement limit; a row added during the copy brings the rows it points to.
- **Weekly backup plugin** (Settings > Plugins): the site copies its database (no media) into its own R2 weekly. Its row shows the
  last good copy; Posts warns when one failed or none finished in 9 days; `GET /api/v1/backup` (`plugin.manage`) says the same.

```sh
blog backup
```

`--no-media` copies only the database (no media, no themes); `--out <dir>` picks another folder. Media comes 6 files
at a time and resumes: `backups/media/manifest.json` has each file's size and SHA-256, so a re-run
fetches only what is missing or changed. A file that fails the size the database records, or R2's
checksum, is not saved; the run goes on and exits 1 (`backup.incomplete`) with a list: run it
again. A file not in R2 (`backup.object_missing`) also exits 1; if all are missing, check the
token's R2 permission (`blog guide token`) or the bucket. Each run records itself as the site's `last_backup`
setting (`at`, `database`, `media` counts or null, `complete`) and in `site.local.toml`; only `blog backup` writes it.

Copy `backups/` off this machine and keep it private: it holds password hashes and drafts. Moving to another
account or domain starts with a backup: `blog guide move`; restoring one: `blog guide restore`.

## Schedule it

Weekly suits most blogs; Time Travel covers the days between. Use absolute paths for the folder and
for `blog` (the folder's own file, or `command -v blog` when built from source). Exit code 1 is an
incomplete copy: read the log, run again. Linux, or a Mac that stays awake: `crontab -e`, then add:

```sh
0 3 * * 0 cd /path/to/site && /path/to/blog backup >> backups/cron.log 2>&1
```

A Mac that sleeps skips cron; launchd runs a missed job on wake. Save as
`~/Library/LaunchAgents/plumblog.backup.plist`, then run once
`launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/plumblog.backup.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>Label</key><string>plumblog.backup</string>
  <key>ProgramArguments</key><array><string>/bin/sh</string><string>-c</string>
    <string>cd /path/to/site &amp;&amp; /path/to/blog backup &gt;&gt; backups/cron.log 2&gt;&amp;1</string></array>
  <key>StartCalendarInterval</key><dict><key>Weekday</key><integer>0</integer><key>Hour</key><integer>3</integer></dict>
</dict></plist>
```
