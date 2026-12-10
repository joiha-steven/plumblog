# Backup

Keep the blog's data safe: what Cloudflare keeps for you, what to copy off it, and when.

All data lives in D1 (posts, users, settings, log) and R2 (media). Code comes with each
release and is never backed up. Run commands in the site's folder (`blog guide setup`).

## What already exists

- **Time Travel**: D1 can return to any minute of the last 7 days (free plan). Every
  `blog deploy` and `blog backup` records a bookmark in `site.local.toml`.
- **SQL dumps**: `blog` reads the database page by page into `backups/<utc>-<database>.sql`
  (mode 0600, ignored by git); Cloudflare's own export refuses a database with a search index.
  The site stays up, but each row read counts against D1's daily limit (5 million, free plan).
  The file opens with the bookmark taken just before and ends with the rows per table.
  `blog deploy` writes one when migrations are pending, or with `--export`.
- **`blog backup`**: a dump without deploying, plus every media file from R2 to
  `backups/media/<r2 key>` and installed themes to `backups/packages/`.

```sh
blog backup
```

`--no-media` copies only the database; `--out <dir>` picks another folder. Media resumes:
`backups/media/manifest.json` has each file's size and SHA-256, so a re-run fetches only what is
missing or changed. A file that fails its size or R2's checksum, or is not in R2, is not saved; the
run exits 1 (`backup.incomplete`, `backup.object_missing`) with a list: run it again (all missing:
check the token's R2 permission, `blog guide token`). Each run is recorded as `last_backup`.

Copy `backups/` off this machine and keep it private (password hashes, drafts). Moving: `blog guide move`.

## On the site itself

Plugin `weekly-backup` (Settings > Plugins) copies the database (not media) into the site's R2 once
a week, a bit every 10 minutes: 1 to 4 days at 15,000 posts (free plan). Each table is as of its own
moment; rows pointing to one added later are dropped: consistent, but may miss edits made meanwhile.
Its row shows the last good copy; Posts warns when one failed or none finished in 9 days (`GET /api/v1/backup`, `plugin.manage`).

## Schedule it

Weekly suits most blogs; Time Travel covers the days between. Use absolute paths (`command -v blog`);
exit code 1 is an incomplete copy: run again. Linux, or a Mac that stays awake: `crontab -e`, add:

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
