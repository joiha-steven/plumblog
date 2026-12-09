# Media clean

Strip hidden data from images that were uploaded before anonymity mode was turned on.

Anonymity mode cleans new uploads only. An older image can still hold camera data (like GPS)
and the file name it had on the owner's device, in R2 and in its URL. Run this right after
turning the mode on, if Settings shows images that still hold hidden data. Run it in the
site's folder (see `blog guide setup`). The mode must be on (not for `--orphans`).

```sh
blog media clean
blog media clean --yes
blog media clean --login <owner> --yes
```

`--login` names the owner the run's log entries name; it is needed only when the site has several owners.

Without `--yes` it prints an estimate and stops. Show the estimate to the owner first. With
`--yes` it backs up the site before any change; keep that backup until the site looks right.
A `blog` older than 0.1.2 gets `410 media.clean_update_blog`: run `blog update`, then again.

## Stray files

`blog media clean --orphans` lists files in R2 that nothing in the database names, over a day
old (a rare failed upload leaves one; the log says `possible orphan`). Show the list to the
owner. With `--yes` each is copied to `backups/`, then deleted.

## What a run does

1. Reads which images are not clean yet. If none are left, it says so and ends.
2. Prints the estimate: images and files left, batches (at most 6 images and 18 files each), database rows read and written, days on the Free plan and days the upload cap needs.
3. With `--yes`, backs up the site to `backups/` and checks every file it will touch. A
   mismatch stops the run before any change.
4. Cleans in batches, printing the rows D1 counted for each. Each image gets a new file with a new name, and every post, revision,
   comment and setting that names the old file is rewritten to the new one. A batch that stops
   partway is put back before the run ends.
5. Waits about 2 minutes, then deletes the old files. Old files are never deleted sooner.
6. Removes spare copies left by an interrupted run.

## What it costs

Every batch reads posts, revisions, comments and a few other tables, so the cost grows with the
site; the estimate gives the numbers. On the Free plan the daily D1 read limit can mean several
days. Cleaned copies also count against the daily upload cap.

## Stopping and resuming

At a daily limit the run stops and says what is left and when the limit resets. A lost
connection is safe: run it again and it picks up where it stopped. Ctrl-C while a batch is being
written can leave that batch half done, so stop between batch lines. If the run says a batch could
not be put back, restore the backup it took (`blog restore`), then run it again.

## What it cannot do

- Clean a file or video (PDF, Office file, ZIP, text, video). Their author names and places cannot be
  removed, so the run leaves them untouched and says how many it kept. `blog backup` still copies them.
- Recall copies already cached by browsers, CDNs, feed readers or web archives.
- Keep the old image URLs working. They answer 404 once an image is cleaned.
