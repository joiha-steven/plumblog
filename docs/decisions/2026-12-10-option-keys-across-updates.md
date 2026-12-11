# Option values across package updates: `was` declares a rename

Date: 2026-12-10. Status: Accepted. Issue #456, item 6.

**Decision.** An option in `theme.toml` or `plugin.toml` may declare `was = "old_key"` (or a list
of up to 8) for the key(s) it replaced. An update still never rewrites or deletes a stored value.
At render time, when the new key has no row of its own, the first listed old key that has a row
supplies the value, checked against the new declaration like any stored value.

- **Why values survive.** Values live in `extension_options` under the package id (not the
  version) and the option key. Installing or activating another version touches none of them.
- **Why read time only.** The stored data stays the owner's, written only by the owner, so a
  rollback finds every value as left: the old version, which has no `was`, reads the old key.
  Nothing is copied at activation either, so no setting is written from a package the owner has
  not yet seen working.
- **Same value everywhere.** `GET /api/v1/{themes,plugins}/<name>/options` adds a row under the new
  key for each carried value (the same lookup, so the admin, the API and AI clients see what the
  page uses). A value the new declaration refuses adds nothing: the form shows the default. The
  form is not dirty on opening, and Discard keeps the carried value. Saving stores it under the
  new key; a row under the new key always wins over the old key.
- **What still falls back.** A dropped option's value is ignored and kept. A carried value that
  fails the new type or limits gives the default and one `option.invalid` line naming the old
  key. An old key named in a `was` is not reported as `option.unknown`.
- **Checks at load.** Each `was` key is a valid option key, not the option's own key, not a
  declared option, listed once, and claimed by no other option; at most 8. A bad one fails the
  load, naming the option. `was` affects nothing else.
- **For authors.** Rename an option by declaring `was` on the new key. Keep it as long as owners
  may still hold the old value.
