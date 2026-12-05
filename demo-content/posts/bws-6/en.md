---
slug: backups-you-have-actually-restored
title: Backups you have actually restored
excerpt: Tomasz describes the backup routine for the workshop site and the one rule that matters: a backup counts only after somebody has restored it.
tags: [software, backups, tools]
series: building-the-workshop-site
series_position: 6
status: published
published_at: 2026-01-15T08:00:00Z
pinned: false
kind: post
cover: backup-restore
comments: true
---
## The backup that was not one

For most of last year we had a backup. I know this because a script ran every night, wrote a file, and sent me a cheerful message saying it had finished. The file was 0 bytes for eleven weeks.

I found out by accident. I was looking for an old version of a post and opened the backup folder to fetch it. Eleven weeks of nightly files, each one empty. The script had been run with a path that no longer existed after I moved a folder, and it had reported success because the command that failed was not the last one in the script.

Nothing was lost, since the site is a folder of text files that also lives in version control. But for those eleven weeks our safety net had been decorative. What I remember most is how the message kept saying that everything was fine.

## What a backup is

A file that has never been restored is a hope. A backup is a copy that you have used to bring something back, and the only way to know is to do it. I now treat the restore as the product and the copy as a by-product.

![Two-step diagram: a database box copied to a vault, then restored to a fresh box](media:backup-restore "Step one copies to the vault. Step two, the one we skipped for eleven weeks, restores into a fresh box and checks it.")

## The routine

Our routine is small. Every night the script packs the site folder and the search index into one archive, writes a checksum next to it, and copies both to a second disk and to a storage bucket in another country. The script stops at the first error.

```bash
#!/usr/bin/env bash
set -euo pipefail

stamp=$(date +%Y-%m-%d)
archive="site-$stamp.tar.gz"

tar -czf "$archive" -C "$HOME/workshop" site
sha256sum "$archive" > "$archive.sha256"

# A zero-byte archive is a failure, not a success.
test -s "$archive" || { echo "empty archive" >&2; exit 1; }

cp "$archive" "$archive.sha256" /Volumes/second-disk/backups/
echo "ok $archive $(stat -f %z "$archive") bytes"
```

Two lines in there come directly from the eleven empty weeks. `set -euo pipefail` makes the script stop at the first thing that goes wrong, and the `test -s` line refuses an empty file. The final message now says how many bytes were written, so an empty archive would be visible in the message and not just in the folder.

> [!WARNING]
> A checksum proves that the file you copied is the file you made. It does not prove that the file is any good. We learned that from the empty archives, whose checksums were perfectly correct.

## The drill

Once a month, on the first Monday, I restore the latest archive into a new folder and open the site from it. I do it on a different machine than the one that made the backup, because a backup that only restores on its own machine has not been tested at all. The checklist lives in the folder next to the script.

- [x] Pick the newest archive and check its size against last week's
- [x] Verify the checksum
- [x] Unpack it into an empty folder on the other laptop
- [x] Build the site from the unpacked files
- [ ] Open three pages and one photograph in the browser
- [ ] Search for a word from the newest post
- [ ] Write the date and the time it took on the card

The ticked items are what I did in December. The last three are open because I typed this post before finishing them, and I will tick them honestly. I time the whole thing. The drill takes me 14 minutes, of which about 6 are waiting for the archive to download from the bucket.

## What the drill found

It found three things in a year, which is more than I expected. The restore did not include the font files, because I had put them outside the site folder. Then it turned out that the bucket's copy was two days behind because of an expired key. The last was a small one: the checklist assumed the other laptop had the build tool installed, and it did not.

None of those would have shown up in a message that says everything is fine. They showed up because a person unpacked the archive and tried to read a page from it, on a machine that had not been told what to expect.

I keep one printed copy of the checklist in the workshop, clipped to the shelf above the glue. Ines tells me it is the only document of mine that she has ever read to the end. She says this because it is short and has boxes to tick.
