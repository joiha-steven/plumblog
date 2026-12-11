# Backup

Keep the blog's data safe: what Cloudflare keeps for you, what to copy off it, and when.

All data lives in D1 (posts, users, settings, log) and R2 (media). Code comes with each
release and is never backed up. Run commands in the site's folder (`blog guide setup`).

## What already exists

- **Time Travel**: D1 can return to any minute of the last 7 days (30 on Workers Paid). Every
  `blog deploy` and `blog backup` records a bookmark in `site.local.toml`.
- **SQL dumps**: `blog` reads the database into `backups/<utc>-<database>.sql` (mode 0600, ignored
  by git; Cloudflare's own export refuses a database with a search index, which every blog has).
  The site stays up; reads count against D1's daily limit (5 million rows, free plan). The file
  ends with row counts. `blog deploy` writes one when migrations are pending, or with `--export`.
- **`blog backup`**: a dump without deploying, plus every media file (pictures with their sizes and
  other files) from R2 to `backups/media/<r2 key>`, installed themes to `backups/packages/`. Long
  rows go in pieces under D1's 100,000-byte statement limit; a row added during the copy brings the
  rows it points to.

```sh
blog backup
```

`--no-media` copies only the database; `--out <dir>` picks another folder. Media resumes where it
stopped (`backups/media/manifest.json`: size and SHA-256 per file). A file that fails its size or
checksum is not saved and the run exits 1 (`backup.incomplete`): run it again. A file not in R2
(`backup.object_missing`) also exits 1; if all are, check the token's R2 permission (`blog guide
token`). Each run is recorded in the `last_backup` setting and `site.local.toml`.
- **Weekly backup plugin** (Settings > Plugins): the site dumps its own database once a week into
  its media bucket (`_plumblog/backups/<run>/`, the newest 4 kept); the database only.
  `blog restore --from-site-backup` brings one back (`blog guide restore`). A copy takes 1 to 4
  days at 15,000 posts, each table as of its own moment: consistent, but may miss recent edits.
- **`blog backup check [<run>]`**: run it once a month. It loads the newest weekly copy into a
  throwaway database in your Cloudflare account, compares each table's rows with the copy's counts,
  deletes it, and exits 0 only if it restores cleanly. The site is not touched.

Copy `backups/` off this machine and keep it private (password hashes, drafts). Moving: `blog guide move`.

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
