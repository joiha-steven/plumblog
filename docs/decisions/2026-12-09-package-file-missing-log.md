# A missing package file in the system log

Date: 2026-12-09. Section: docs/ARCHITECTURE.md, System log ("Recorded"). Issue #456.

**Decision.** When a reader asks for a listed file of the active theme or a plugin and its stored
copy is gone (the race left open by `2026-12-09-package-remove`), the asset route answers 404 for
that file only, as before, and the owner now sees it in the system log: kind
`package.file_missing` (warning), subject `<id> <version>`, fields `kind`, `hash`, `path`. The fix
it points to is uploading that zip again.

**Once per file of a version.** One statement, `INSERT ... SELECT ... WHERE NOT EXISTS` (same kind,
same detail), so isolates racing on the same file cannot both write; the kind's index keeps the
check small. Each isolate also remembers the files it reported, so repeated 404s reach D1 once per
isolate. No migration and no claim table. Once retention prunes the row, a file still missing is
logged again, which is the point.

**Where.** `crates/worker/js/packages.mjs` writes it, without loading the wasm or the admin code,
since the asset path never does. Request id: the `cf-ray`, else a random UUID.

**Subject without `@`.** The log's redaction reads `name@host.tld` as an email, and
`id@1.2.0#hash` matches that, so the subject is `id version` and the hash is a field.
`theme.changed` and `plugin.changed` subjects are `id@version#hash` today and show as
`{redacted}` in the admin; that is a separate fix.
