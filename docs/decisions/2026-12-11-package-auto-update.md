# Per-package automatic updates, patch versions only

Date: 2026-12-11. Section: docs/ARCHITECTURE.md, Theme and plugin packages. Issue #456 item 3.

Status: Accepted

**Decision.** The owner can switch automatic updates on for one installed theme or plugin (off for
every package until they do). Once a day, in the run after the daily check, the Worker installs the
update the check cached for such a package, through the same function as the Update button, when
every one of these holds; otherwise the update stays a click.

- **A patch.** The offer has the version in place's major and minor, a higher patch and no
  pre-release (`plumblog_model::package_auto::patch_only`). A minor or major bump is never
  automatic. The check caches only the newest offer, so a patch behind a newer minor waits for a click.
- **Same publisher.** The package has a pinned author key, and the zip's signature verifies under
  it (`zip_open`, as for a click). An unsigned package, or one signed by another key
  (`package.key_changed`), is never automatic.
- **No new outside host.** A plugin update is sent with an empty `accept_hosts`, so any host the
  replaced version did not declare is `package.hosts_added` and nothing is written.
- **Everything else is the click's path.** Offer held to the cached address, sha256 and size,
  anonymity off, the replaced version still active (a stopped plugin's update is installed, never
  switched on), then a theme's smoke render and switch back (decision `2026-12-10-update-auto-revert`).
  A theme that cannot render the site is switched back by itself, as for a click.

- **The switch.** Setting `package_auto_update`: a JSON list of `theme:<id>` / `plugin:<id>`
  (at most 64), session only, validated on write. List rows of a switched-on package carry
  `auto_update: true`; the admin shows the switch on the row in use.
- **Its own run.** Minutes 200-209 of the UTC day (03:20), the run after the daily one: an install is
  some thirty calls, the daily check's budget is a few. `entry.mjs` wakes the wasm for that run only
  when the setting holds an entry. One install per run; a candidate that turns out manual costs 3
  calls, a refused one at most 8 (measured 2, 3 to 4 and 26 to 27 for an install), and the step stops when fewer than 37 remain.
- **Said, never silent.** `Principal::Auto` stands for the Worker: no user, no permission, every
  line it writes has `via=auto`. An install is `theme.changed` / `plugin.changed` with
  `action=auto_update` and `detail` `from -> version, installed|reverted` (plus the install's own
  `update` line and, for a revert, `theme.update_reverted`). A refusal is the same event as a warning
  with the error code (`auto_update_refused`). A candidate that is simply not automatic (a minor bump,
  unsigned, nothing cached) writes nothing: the admin still shows Update to X.

**Never twice.** A version that already has a row (installed before, so also one that was rolled back)
is never installed by the automatic run again: only a click does. Otherwise a rolled-back patch would be
put live, rendered and reverted every day. A package uninstalled while its switch is on is skipped.

**Free plan CPU.** Measured on a real Free-plan account with an 861 KB theme: click install 245 ms,
automatic install 157 ms, daily tick with a found update 126-134 ms (Cloudflare's docs say 10 ms; none of
these runs was cut off, so it is not enforced today). Work per run is kept to one install.

**Limits.** One package a day at most, so three switched-on packages with patches take three days.
A refused update is tried again the next day (one warning a day) until the offer changes.
