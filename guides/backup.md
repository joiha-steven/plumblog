# Backup

Keep the blog's data safe: what Cloudflare keeps for you, what to copy off it, and when. All data lives in D1 (posts, users, settings, log) and R2 (media); code comes with each release. Run commands in the site's
folder (`blog guide setup`).

## What already exists

- **Time Travel**: D1 can return to any minute of the last 7 days (30 on Workers Paid). Every `blog deploy` and `blog backup` records a bookmark in `site.local.toml`.
- **SQL dumps**: `blog` reads the database page by page into `backups/<utc>-<database>.sql` (mode 0600, ignored by git; Cloudflare's own export refuses a search index). The site stays up, but each row read counts
  against D1's daily limit (5 million, free plan). The file opens with its bookmark and ends with the rows per table. `blog deploy` writes one before migrations or with `--export`.
- **`blog backup`**: a dump without deploying, plus every media file (pictures with their sizes, PDF, Office, ZIP, text, video) from R2 to `backups/media/<r2 key>`, installed themes to `backups/packages/`. Long rows go
  in pieces under D1's 100,000-byte statement limit; a row added during the copy brings the rows it points to.

```sh
blog backup
blog backup check
```

`--no-media` copies only the database; `--out <dir>` picks another folder. Media comes 6 files at a time and resumes (`backups/media/manifest.json`: size and SHA-256 per file). A file that fails its size or checksum is
not saved and the run exits 1 (`backup.incomplete`): run it again. A file not in R2 (`backup.object_missing`) also exits 1; if all are, check the token's R2 permission (`blog guide token`). Each run records itself in
`last_backup` and `site.local.toml`.
- **Weekly backup plugin** (Settings > Plugins): the site dumps its own database (not the media) once a week into its media bucket (`_plumblog/backups/<run>/`, the newest 4 kept), no computer needed. `blog restore
  --from-site-backup` brings one back (`blog guide restore`). A copy takes 1 to 4 days at 15,000 posts (free plan): each table is as of its own moment, rows pointing to one added later are dropped, so it is consistent
  but may miss edits made meanwhile. The plugin's row shows the last good copy; Posts warns when one failed or none finished in 9 days (`GET /api/v1/backup`).
- **`blog backup check [<run>]`**: monthly. Loads the newest weekly copy into a scratch database, compares row counts, runs SQLite's checks, deletes it (and any left by an earlier run); `--key-file <file>` if encrypted.

Copy `backups/` off this machine and keep it private (password hashes, drafts). Moving: `blog guide move`.

## Encrypt it (opt in)

Make a key pair once: `blog backup` (and `blog deploy`'s own copy) then writes `<utc>-<database>.<key fingerprint>.sql.enc`, and after `key push` the weekly plugin encrypts its copies too. Without a key, `blog backup`
says its dump is plain.

```sh
blog backup key new --out ~/plumblog-backup.key
blog backup key push
```

`--out` must be outside the site folder (`blog` refuses it there: the folder may be a git repo). Move the key file into a password manager and keep a second copy offline. **Lose it and every copy made for it is
unreadable for good**; Time Travel still works. Restore with `--key-file <file>` (`blog guide restore`). Media files are not encrypted (the blog's public pictures). A new key leaves old copies on the old key; restoring
any copy keeps the site's current key.

## Schedule it

Weekly suits most blogs; Time Travel covers the days between. Use absolute paths (`command -v blog`); exit 1 is an incomplete copy: run again. Linux, or a Mac that stays awake: `crontab -e`, add:

```sh
0 3 * * 0 cd /path/to/site && /path/to/blog backup >> backups/cron.log 2>&1
```

A Mac that sleeps skips cron; launchd runs a missed job on wake. Save as `~/Library/LaunchAgents/plumblog.backup.plist`, then run once `launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/plumblog.backup.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>Label</key><string>plumblog.backup</string>
  <key>ProgramArguments</key><array><string>/bin/sh</string><string>-c</string>
    <string>cd /path/to/site &amp;&amp; /path/to/blog backup &gt;&gt; backups/cron.log 2&gt;&amp;1</string></array>
  <key>StartCalendarInterval</key><dict><key>Weekday</key><integer>0</integer><key>Hour</key><integer>3</integer></dict>
</dict></plist>
```
