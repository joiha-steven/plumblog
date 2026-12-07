# Media clean

Strip hidden data from images that were uploaded before anonymity mode was turned on.

Anonymity mode cleans new uploads only. An older image can still hold camera data (like GPS)
and the file name it had on the owner's device, in R2 and in its URL. Run this right after
turning the mode on, if Settings shows images that still hold hidden data. Run it in the
site's folder (see `blog guide setup`). The mode must be on, or the command refuses.

```sh
blog media clean
blog media clean --yes
blog media clean --login <owner> --yes
```

`--login` names the owner the run's token belongs to; it is needed only when the site has several owners.

Without `--yes` it prints an estimate and stops. Show the estimate to the owner first.

## What a run does

1. Reads which images are not clean yet. If none are left, it says so and ends.
2. Prints the estimate: images and files left, batches (at most 6 images and 18 files each), database rows read, days on the Free plan and days the upload cap needs.
3. With `--yes`, backs up the site to `backups/` and checks every file it will touch. A
   mismatch stops the run before any change.
4. Cleans in batches, printing the rows D1 counted for each. Each image gets a new file with a new name, and every post, revision,
   comment and setting that names the old file is rewritten to the new one. A batch lands
   whole or not at all.
5. Waits about 2 minutes, then deletes the old files. Old files are never deleted sooner.
6. Removes spare copies left by an interrupted run.

## What it costs

Every batch reads each row of posts, revisions, comments and a few other tables, so the cost
depends on the size of the site. The estimate gives the numbers for this one. On the Free plan
the daily D1 read limit can mean several days. Paid plans cost time, not money.
Cleaned copies also count against the daily upload cap.

## Stopping and resuming

When a daily limit is hit, the run stops and says how many images are cleaned and left, and
when the limit resets. Run it again the next day. Ctrl-C is safe at any point, and so is a lost
connection. The command keeps no local state. A re-run picks up where it stopped.

## The token

The run makes its own token, valid for one hour, which can only call the image cleanup routes.
It is revoked when the run ends, even on Ctrl-C. If the run says revoking failed, run
`blog token revoke <id> --yes` with the id it printed. Otherwise the token expires within the hour.

## What it cannot do

- Clean a file or video (PDF, Office file, ZIP, text, video). Their author names and places cannot be
  removed, so the run leaves them untouched and says how many it kept. `blog backup` still copies them.
- Recall copies already cached by browsers, CDNs, feed readers or web archives.
- Keep the old image URLs working. They answer 404 once an image is cleaned.
