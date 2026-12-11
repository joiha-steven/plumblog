# Updates of installed plugins

Date: 2026-12-10. Section: docs/ARCHITECTURE.md, Theme and plugin packages. Issue #456 item 4.

Status: Accepted

**Decision.** Plugins join the daily update check and the one-click install (decisions
`2026-12-08-package-updates`, `2026-12-10-package-update-install`), with one more rule: a plugin
update that declares an outside host its version in place did not never installs, and so never
runs, without the owner's explicit yes to exactly those hosts.

- **Check.** A plugin's `update_url` is read from its stored `plugin.toml.json`. Its offers must fit
  the contract `API` (what `plugin.toml` `api` is checked against at load), not `THEME_API`. Its
  cache entry is `plugin:<id>`; a theme keeps its bare id, so caches written before stay valid.
  Themes and plugins share one budget (`MAX_IDS` 8, `MAX_CALLS` 16), oldest-checked first, and
  one D1 query reads both kinds.
- **Hosts compared before anything is stored.** `zip_open` holds the download to the offer, checks
  the key pin, then compares the update's `capabilities.hosts` with those of the version it
  replaces: the active one, else the newest installed (a stopped plugin's). When that document
  cannot be read, every host counts as new. Added hosts are 409 `package.hosts_added` with
  `hosts` (sorted); no file, document, row, pin or site change is written.
- **Exactly those hosts.** The owner's yes is `accept_hosts`, which must name the added set
  exactly (order and repeats aside). A smaller, larger or other set is the same 409 with the real
  set, so a set that changed between the question and the yes is asked again. Removed hosts need
  no question; with none added, `accept_hosts` is not looked at.
- **Never switched on by itself.** As for themes, the update becomes active only when the version
  it replaces still is; a stopped plugin's update stays installed.
- **Admin.** Update to X on plugin rows; on `package.hosts_added` the same question turns into
  one that lists the hosts as text and says the plugin will talk to them, with Cancel and a
  confirm that sends the request again with those hosts.
- **Not covered here.** Switching by hand to an uploaded version that declares more hosts does
  not ask this question yet; the upload asks its own trust question.
- **Known limits.** The check that the replaced version is still active and the activation that
  follows are two D1 calls: a Stop in a second tab of the same owner within those few
  milliseconds can be undone by the update (hosts stay those the owner saw). The daily check
  reads at most 500 package rows, plugins first, so a site with that many plugin versions would
  skip themes until the oldest are removed.
