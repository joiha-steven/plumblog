# Update from the admin

Update the blog to the newest release without a terminal: Settings > Update, owner only, signed-in
session only (an API token cannot start an update). The CLI way is in `setup` (Updating).
What the blog sends out while checking for a release: `docs/privacy.md`.

## Do it

1. In Settings > Update turn on "Allow updates from the admin" (off by default). It shows your version
   and the newest release with its notes.
2. Paste a Cloudflare API token with two permissions on your account: Workers Scripts Edit and
   D1 Edit (`blog guide token`). It is used for this update only and sent with each step.
3. The "Remember the token for updates" switch is off by default. On, the token is kept as a Worker
   secret and the blog can read it; use a Cloudflare account only for the blog.
4. Press Start. Keep the page open: it drives the update one step at a time.
5. When it says done, reload the admin to get the new files.

A blog deployed before one-click updates needs one `blog deploy` from the computer first.
## What happens

1. The release's signed checksum list and its files are checked; one that fails is never installed.
2. The new files are uploaded, then a restore point of the database is taken (a D1 bookmark).
3. Database changes (migrations) run, then the new version goes live as a test version at 0%
   of traffic, beside the old one.
4. The admin calls the test version and the server records its proof: three in a row, by the
   end of 180 seconds. Then the new version takes all traffic; short of three, it is rolled back.
5. If the proofs do not come, or a step fails after the test version exists, the old version is
   put back automatically. Cancel is possible only while the database is untouched.

## Troubleshooting

- `update.rollback_first`: a failed update still holds its test version. Roll back if the page
  offers it, then press "Done, start over" and start again.
- Cloudflare error 10215 when saving or forgetting the token: Cloudflare refuses secret changes
  while the last uploaded version is not live, even after a rollback. Change the token after the
  next update (or `blog deploy`) finishes.
- `health_timeout`: the new version did not come online within 3 minutes. The old version is back.
  Database changes stay; to undo them use the restore point shown on the page (ask the owner
  first; it rewinds posts written since):

  ```sh
  blog rollback --db <bookmark> --yes
  ```
- Stuck at the same step after the restore point (Continue keeps failing, or the page says
  `update.run_busy` for over 10 minutes): reopen Settings > Update and press "Stop this update".
  The run ends `stalled`; database changes stay, so restore with the command the page shows, then
  press "Done, start over".
- `migration_failed`: a database change failed, so the new version never went live and the old one
  still serves. The change may be half applied: restore with the same command and the bookmark
  shown on the page before anything else is written, then press "Done, start over".
- A release that fails its safety check (signature or hash) is never installed. Do not work
  around it; check again later or use `blog update` and read its message.
- "Blocked" notes: `min_from` (update with the `blog` tool first), a release without an admin
  pack (use `blog update`), GitHub unreachable (try again later).
- The page lost the connection mid-run: reopen Settings > Update; it finds the run and offers
  Continue. The token is asked again unless remembered.
- A redirect saved before 0.1.2 with `*` in its path (like `/old/*`) was one plain address, not a
  folder. Delete it in Settings > Redirects, or edit it to save it as a real folder redirect. If
  a folder redirect `/old/*` exists too, deleting it removes both.
- Anything else: `blog guide troubleshoot`; the system log has the code and request id.
