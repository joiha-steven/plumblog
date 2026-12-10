# "Allow updates from the admin" is an owner switch, off by default

Date: 2026-12-10. Status: Accepted. Issue #457, item 8.

**Decision.** The setting `admin_updates` (`plumblog_model::api::ADMIN_UPDATES_SETTING`, JSON
`true`, absent means off) decides whether the admin updater may start. It is session only, like
the anonymity switch (`SESSION_ONLY_SETTINGS`): a leaked owner token must not turn on the one
feature that can change the running Worker.

- While off, `POST /api/v1/update/run` with `action: "start"` and `PUT /api/v1/update/token`
  with `remember: true` answer 403 `update.admin_disabled`. Nothing else is held back:
  `GET /api/v1/update` (the release and its notes, plus `admin_updates` so the page knows),
  the health probe, and every way out of a run or a stored token (`next`, `cancel`, `rollback`,
  `dismiss`, `abandon`, `remember: false`). Switching off in the middle of a run therefore
  never strands it.
- The switch covers changing the blog's running code with the Cloudflare token. It does not cover
  `POST /api/v1/packages/update` (a theme update from its author, same power as uploading the zip).
- The check is in the wasm (`api/v1/update.rs`), before the JS module is loaded, so a refusal
  costs one settings read and no module import.
- Settings > Update shows the switch first, with one sentence on what the updater can do and
  that `blog update` is the alternative. While off the page still shows the release and its
  notes but no token field and no Start button, and says why. The switch saves at once and
  alone (`PUT /api/v1/settings/admin_updates`); a refused save puts it back.
- Sites that upgrade have no row, so the admin updater is off until the owner turns it on.

**Why.** The updater needs a Cloudflare token that can change every Worker and database on the
account. A blog whose owner never wanted that should not carry the route. An opt-in the owner
makes once, in a signed-in session, is the smallest honest guard.

**Not chosen.** A build or deploy flag (the owner could not turn it on without a deploy); an
API-token-settable switch (defeats the point); a new route (the settings route already has
session-only keys).
