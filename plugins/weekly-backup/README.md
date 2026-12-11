# weekly-backup

Turn it on and your site copies its whole database into its own R2 bucket once a week, with no computer of yours involved. It is the safety net for the day your laptop is gone or a bad edit slipped through.

- **What is saved:** every table, the same file `blog backup` writes (posts, pages, tags, comments, settings, users). Not saved: photos and other media (they already live in R2), sign-in sessions and rate-limit counters.
- **When:** the first copy starts after 03:20 UTC once the plugin is on, then once every 7 days. A copy is made a little at a time, every 10 minutes, so the site never slows down: about a day for 15,000 short posts, up to four days when they are long.
- **Option:** `keep`, how many copies to keep (1 to 52, default 4). Older ones are deleted after each new copy is checked.
- **Checked:** each copy is read back and compared before it counts. A copy that fails three times in a row is thrown away and tried again the next day; the system log says why.
- **Turning it off** while a copy is being made deletes that unfinished copy. Finished copies stay.
- **Where:** `_plumblog/backups/<time>/` in the site's media bucket, never served to readers.
- **Encrypted, if you want:** after `blog backup key new` and `blog backup key push`, every copy is locked with your key before it is stored; the site itself cannot read it back. Lose the key and those copies are gone for good (`blog guide backup`).
- **No slots:** it adds nothing to your pages. The job itself is part of plumblog (docs/decisions/2026-12-10-weekly-backup.md); this plugin only switches it on.

Restoring from one of these copies needs the `blog` command on your computer; that command is not released yet.
