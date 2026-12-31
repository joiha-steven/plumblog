# Anonymity mode

Owner decision, 2026-12-05. A site-level switch, setting `anonymity` (JSON `true`/`false`; no row is off),
default off. Goal: whoever takes over the admin, the database, a backup or the Cloudflare account learns
as little as possible about the owner. Not a goal: hiding anything from Cloudflare itself, hiding the
author byline, warning at publish time, or an anonymity guide (owner rejected all four).

## Who may switch it

The owner only (`settings.manage`), and only from a signed-in session (`SESSION_ONLY_SETTINGS`): a leaked
owner token must not be able to turn it off and start collecting again. Any value but `true`/`false` is
refused, so a typo never switches it. Turning it on also takes the password or a passkey
(`2026-12-31-setup-only-settings.md`).

## What "on" does

Every rule is enforced in the storage layer's SQL, gated on the stored setting (`EXISTS (SELECT 1 FROM
settings WHERE key = 'anonymity' AND value_json = 'true')`), so no route, job or future caller can forget
it and no rule costs an extra D1 read. The in-memory store mirrors each one; the store contract tests run
against both.

- System log: no sign-in events (`auth.sign_in`, `auth.sign_in_failed`, `auth.sign_in_locked`,
  `auth.sign_out`): the insert writes nothing. Sign-out is included because it dates a session as well as
  a sign-in does. Retention is 7 days instead of 90.
- Passkeys: no device name and no last-used time. A new passkey is stored with name `''`, a sign-in
  updates the counter but leaves `last_used_at` NULL; the account page shows neither (the API sends
  `""`/`null`). The passkey-added log entry names no passkey.
- API tokens: revoking deletes the row instead of marking it (a deleted token is refused like an unknown
  one, the same final answer). Disabling a user deletes their tokens the same way.
- Invites: an accepted invite is deleted in the same write that creates the user.
- Time zone: the whole site runs on UTC. `site_timezone` is deleted and writing it is refused with
  `settings.anonymity_on` by migration 0027's triggers, whoever writes (the API, `blog`'s direct D1
  writes, a hand-run query), so a switch-on racing a zone save cannot leave a zone stored; the reader ignores a stored zone even if one appears. The admin shows times in
  the browser's own zone, computed in the browser and never sent or stored. No log entry or webhook carries
  a zone (a settings change logs the key only, as before).
- Public dates: feeds (Atom, RSS, JSON Feed), the sitemap, JSON-LD and `article:published_time` carry the
  UTC day only: the instant is cut to 00:00:00Z before it is written. `article:published_time` is not in
  the owner's list but carries the same instant as JSON-LD, so leaving it would defeat the rule. Lists keep
  their real order (posts of one day stay in publish order).
- Uploads: every metadata block is removed, not only location (`image_strip::Mode::All`): EXIF, XMP, IPTC,
  comments, text chunks, MPF, gain maps and anything after the first JPEG image. Kept, because the picture
  is drawn wrong without them: the colour profile (ICC) and, when the photo is rotated, a new EXIF block
  holding only the orientation. The file name in the R2 key and the public URL is random
  (`<16 hex>.<ext>`), never the uploaded name.

## Turning it on

The switch-on request runs one sweep, in the same request, gated the same way: deletes `site_timezone`,
revoked tokens and used invites, clears every passkey name and last-used time, and deletes sign-in log
entries and entries older than 7 days (at most 2,000 per pass, 3 passes, like retention). The daily job
runs the same sweep (one batch, no extra read; a no-op while off), so a backlog drains over the next days.
Media already uploaded keeps its metadata and names until the owner runs "clean existing media", which
rewrites every original after a backup (its own PR).

Details found while building it:

- The sweep's log delete is gated in its LIMIT (`LIMIT CASE WHEN <on> THEN 2000 ELSE 0 END`), not in a
  WHERE term: as a WHERE term this SQLite walked the whole log even while off (41,042 VM steps at 10,000
  rows); LIMIT 0 stops before the walk. A plan test pins it (`d1/anonymity.rs`). The other sweep
  statements scan tables of a few rows (tokens, invites, passkeys).
- Scratch-SQLite drill (every migration, 10,000 log rows): 0027 applies in 0.14 ms and changes no row;
  a re-run changes nothing; each sweep pass deletes 2,000 log rows in about 4 ms; the trigger bodies
  and the gate are primary-key lookups.
- The daily run's worst case grows by 4 subrequests (`webhooks::ANONYMITY_USED`: 3 passes and a failure
  entry); a daily run with nothing to publish now sends 11 deliveries, not 12.
- An upload reads the setting once (one D1 query). The client-hash dedupe runs before the scrub, so a
  photo uploaded before the mode was on is answered with that older item; "clean existing media"
  rewrites those.
- Strip-all details: the JFIF thumbnail is dropped (it is a second picture, maybe uncropped); a rotated PNG
  or WebP keeps a one-entry orientation EXIF as JPEG does (PM review: a sideways photo is a visible
  bug; re-drawing the pixels is not possible in the Worker, which never decodes images; a WebP without
  a VP8X header cannot carry EXIF, and had none); an ICC profile may name its maker (`desc`, `dmnd`) and stays, because
  colours are drawn wrong without it.
- AVIF (PM review: the first version only blanked Exif and XMP items and passed every other box).
  Threat model for every format: metadata that real devices and encoders write without the writer
  knowing; bytes a writer deliberately hides in their own file are out of scope, since the uploader
  is a site writer. Nothing moves (iloc offsets are absolute); what is dropped becomes zeros or a
  zeroed `free` of the same length. Kept, exactly:
  - top level: `ftyp`, one `meta`, `mdat`; any other box (`uuid` XMP, `udta`, `free` with leftovers)
    is dropped;
  - in `meta`: `hdlr` (its name, often the encoder, zeroed), `pitm`, `iloc`, `iinf` (only `infe`
    boxes, their item names and content types zeroed), one `iref`, `iprp`, `idat`, `dinf` (`url `/`urn `
    location strings zeroed); bytes past the parsed fields of `iloc`, `iref` and `infe` are zeroed;
  - in `ipco`, only when `ipma` uses them: `ispe`, `pixi`, `av1C`, `colr`, `irot`, `imir`, `clap`,
    `pasp`, `clli`, `mdcv`, `auxC`, `a1lx`, `a1op`, `lsel`. `colr` only as `nclx` (bytes after its 7
    zeroed), `prof` or `rICC`. Any other property (`udes` description, `itai` times, vendor boxes) is
    dropped and its `ipma` associations point at index 0 with the essential bit cleared; a kept image
    that marks a dropped property essential is refused. Fields after the fixed part of a kept property,
    and `auxC`'s `aux_type` string, stay as written;
  - item data only for image items (`av01`, `grid`, `iovl`, `iden`, `tmap`), and for `grid`, `iovl` and
    `tmap` only their parsed structure (bytes after it zeroed). Every other item's data (a `jpeg` or
    `hvc1` thumbnail with its own EXIF, `uri `, vendor items, XMP) and every `mdat`/`idat` byte no image
    item uses is zeroed. An Exif item is overwritten with an empty but valid Exif (offset 0, a TIFF with
    an empty IFD0, then zeros): libavif refuses a whole file whose Exif payload is all zeros ("Invalid
    Exif payload"), which the worker test showed;
  - the ICC profile in `colr` (`prof`/`rICC`), as in the other formats: it can carry its own creation
    date and text (`desc`, `cprt`), which describe the profile, not the photo.

  Refused (400, reason in the log): an animated AVIF (`moov`: track creation times, `udta` GPS), no
  `meta`, two `ipco`s or two `iref`s, a primary item or an image whose reference points at a dropped
  item, item data outside `mdat`/`idat`, construction method 2, an Exif item too short to empty, an
  `iden` item with data, a cut-off `grid`, `iovl` or `tmap`, a `tmap` of an unknown version, a `colr`
  of another type, an image item whose data overlaps another item's. So an animated AVIF cannot be
  uploaded while the mode is on. Still AVIFs from `avifenc` pass and decode to the same pixels (avifdec, Y4M compared). The
  `ipma` walk is charged to the work budget with a flag per property, so a crafted table costs
  milliseconds (4096 entries x 255 associations: 0.7 ms release).
- A switch-on whose sweep fails answers the error with the switch already saved; saving it again re-runs
  the sweep, and so does the daily run.

## Turning it off

Safe and one-way for data: nothing deleted comes back (log entries, revoked tokens, used invites, passkey
names and times, the old time zone). From then on the normal rules apply again; the admin says so next to
the switch.

## Known limits, accepted

- Sessions keep `created_at`/`expires_at` (a session renewal dates the last visit within its lifetime);
  users and posts keep their own timestamps. Not in the owner's list.
- Passkey sign counters still grow with each sign-in (a count, not a time).
- Cloudflare sees everything a Worker sees; while the mode is on, every `blog deploy` (not `theme push`)
  tells the account all it can, after the new version passed its checks: Workers Logs and Logpush off
  (`PATCH .../workers/scripts/{script}/script-settings` `{"logpush": false, "observability":
  {"enabled": false, "logs": {"enabled": false, "invocation_logs": false}, "traces": {"enabled": false}}}`:
  the reference lists `observability.enabled` and `observability.logs.enabled` as separate switches, so
  both go off; script settings, not part of a version; tail consumers named in its reply
  (`result.tail_consumers`) still get the logs, so a warning names them and they stay), and workers.dev with its preview URLs
  off (`POST .../subdomain` `{"enabled": false, "previews_enabled": false}`) only once the custom domain
  has served a version: with no domain, or one not yet serving, workers.dev stays on and a line says
  why. Every step is tried; a failed one prints a line and the command exits `deploy.anonymity_incomplete`
  while the version stands; both calls are idempotent, so a re-run fixes it. A failed read of the mode
  stops the deploy before any change (`deploy.anonymity_unreadable`). `blog setup` does not turn
  workers.dev back on while the mode is on and the domain works. Switching the mode off turns none of
  these back on: logs in the dashboard, workers.dev with `blog setup`.

## Proof

- Store contract (memory and D1): `anonymity_off_keeps_everything`,
  `anonymity_on_stores_nothing_forbidden`, `anonymity_sweep_clears_and_off_keeps_it_cleared`
  (red with the memory triggers removed).
- `tools/worker-test/anonymity.test.mjs`: the switch, the sweep, sign-ins, revoke, zone refusal, UTC,
  public dates, an upload, the daily run's budget, switching off (red with the sweep and log gate
  removed: 4 of 8 fail).
- Native: `image_strip::all` tests, `feeds` and spring `anonymity_mode_states_the_day_only`,
  `reader_db` `anonymity_mode_ignores_a_stored_zone`, the sweep plan test.
